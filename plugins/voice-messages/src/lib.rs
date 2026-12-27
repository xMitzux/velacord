use std::cell::RefCell;

use velacord::plugin::{
   commands::{
      Command,
      CommandOption,
      CommandShape,
      Invocation,
      OptionKind,
      OptionValue,
      Outcome,
      declare_command,
   },
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   host::now,
   http::{
      Method as HttpMethod,
      Request as HttpRequest,
      fetch,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   types::Place,
   ui::toast,
};

const VOICE_FLAG: u64 = 1 << 13;
const SILENT_FLAG: u64 = 1 << 12;
const FILE_NAME: &str = "voice-message.ogg";
const OPUS_RATE: f64 = 48_000.0;
const WAVE_POINTS: usize = 256;
const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
}

struct Audio {
   seconds:  f64,
   waveform: String,
}

fn read_u16(bytes: &[u8], at: usize) -> Option<u16> {
   Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn read_i64(bytes: &[u8], at: usize) -> Option<i64> {
   Some(i64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

fn packets(bytes: &[u8]) -> Result<(Vec<usize>, i64, u16), &'static str> {
   let mut sizes = Vec::new();
   let mut current = 0usize;
   let mut last_granule = 0i64;
   let mut pre_skip = 0u16;
   let mut seen_head = false;
   let mut index = 0usize;
   let mut at = 0usize;
   while at < bytes.len() {
      if bytes.get(at..at + 4) != Some(b"OggS") {
         return Err("This file isn't an Ogg file");
      }
      let granule = read_i64(bytes, at + 6).ok_or("The file ends too early")?;
      let segments = usize::from(*bytes.get(at + 26).ok_or("The file ends too early")?);
      let table = bytes.get(at + 27..at + 27 + segments).ok_or("The file ends too early")?;
      let mut data = at + 27 + segments;
      for &lace in table {
         let lace = usize::from(lace);
         if index == 0 && !seen_head {
            let packet = bytes.get(data..data + lace).ok_or("The file ends too early")?;
            if packet.starts_with(b"OpusHead") {
               pre_skip = read_u16(packet, 10).unwrap_or(0);
               seen_head = true;
            }
         }
         current += lace;
         data += lace;
         if lace < 255 {
            if index >= 2 {
               sizes.push(current);
            }
            index += 1;
            current = 0;
         }
      }
      if granule > 0 {
         last_granule = granule;
      }
      at = data;
   }
   if !seen_head {
      return Err("This file isn't Opus audio. Save it as Ogg Opus first");
   }
   if sizes.is_empty() {
      return Err("This file has no sound in it");
   }
   Ok((sizes, last_granule, pre_skip))
}

fn base64(bytes: &[u8]) -> String {
   let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
   for chunk in bytes.chunks(3) {
      let triple = (u32::from(chunk[0]) << 16)
         | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
         | u32::from(*chunk.get(2).unwrap_or(&0));
      for (position, shift) in [18, 12, 6, 0].into_iter().enumerate() {
         if position <= chunk.len() {
            out.push(char::from(BASE64[((triple >> shift) & 63) as usize]));
         } else {
            out.push('=');
         }
      }
   }
   out
}

fn waveform(sizes: &[usize]) -> String {
   let points = sizes.len().clamp(1, WAVE_POINTS);
   let buckets = (0..points)
      .map(|point| {
         let start = point * sizes.len() / points;
         let end = ((point + 1) * sizes.len() / points).max(start + 1);
         let slice = &sizes[start..end.min(sizes.len())];
         slice.iter().sum::<usize>() / slice.len().max(1)
      })
      .collect::<Vec<_>>();
   let quiet = buckets.iter().copied().min().unwrap_or(0);
   let loud = buckets.iter().copied().max().unwrap_or(1).max(quiet + 1);
   let levels = buckets
      .iter()
      .map(|size| u8::try_from((size - quiet) * 255 / (loud - quiet)).unwrap_or(u8::MAX))
      .collect::<Vec<_>>();
   base64(&levels)
}

fn inspect(bytes: &[u8]) -> Result<Audio, &'static str> {
   let (sizes, granule, pre_skip) = packets(bytes)?;
   #[expect(clippy::cast_precision_loss, reason = "a sample count well under 2^52")]
   let seconds = ((granule - i64::from(pre_skip)).max(0) as f64 / OPUS_RATE).max(0.1);
   Ok(Audio {
      seconds,
      waveform: waveform(&sizes),
   })
}

fn quoted(text: &str) -> String {
   let mut out = String::from("\"");
   let mut rest = text;
   while let Some(at) = rest.find(|letter: char| letter < ' ' || matches!(letter, '"' | '\\')) {
      let (plain, special) = rest.split_at(at);
      out += plain;
      out += &match special.as_bytes()[0] {
         byte @ (b'"' | b'\\') => format!("\\{}", char::from(byte)),
         b'\n' => "\\n".to_owned(),
         byte => format!("\\u{byte:04x}"),
      };
      rest = &special[1..];
   }
   out + rest + "\""
}

async fn discord(method: WriteMethod, path: String, body: String) -> Result<String, String> {
   let response = send(Write {
      method,
      path,
      body: Some(body),
   })
   .await
   .map_err(|err| format!("Discord couldn't be reached ({})", err.name()))?;
   if !(200..300).contains(&response.status) {
      write(Level::Warn, &format!("voice message: HTTP {} {}", response.status, response.body));
      return Err(format!("Discord said no (error {})", response.status));
   }
   Ok(response.body)
}

async fn send_voice(channel: u64, bytes: Vec<u8>, audio: &Audio, silent: bool) -> Result<(), String> {
   let slot_request = format!(
      r#"{{"files":[{{"filename":"{FILE_NAME}","file_size":{},"id":"0","is_clip":false}}]}}"#,
      bytes.len()
   );
   let answer = discord(WriteMethod::Post, format!("/channels/{channel}/attachments"), slot_request).await?;
   let slot = Value::parse(&answer)
      .and_then(|body| body.get("attachments")?.items().into_iter().next())
      .ok_or("Discord didn't give an upload spot")?;
   let upload_url = slot.get("upload_url").and_then(|url| url.text()).ok_or("Discord didn't give an upload spot")?;
   let uploaded = slot
      .get("upload_filename")
      .and_then(|name| name.text())
      .ok_or("Discord didn't give an upload spot")?;
   let put = fetch(HttpRequest {
      method:  HttpMethod::Put,
      url:     upload_url,
      headers: vec![("Content-Type".to_owned(), "audio/ogg".to_owned())],
      body:    Some(bytes),
   })
   .await
   .map_err(|err| format!("The upload failed ({err:?})"))?;
   if !(200..300).contains(&put.status) {
      return Err(format!("The upload failed (error {})", put.status));
   }
   let flags = VOICE_FLAG | if silent { SILENT_FLAG } else { 0 };
   let nonce = now().saturating_sub(DISCORD_EPOCH) << 22;
   let message = format!(
      r#"{{"flags":{flags},"channel_id":"{channel}","content":"","nonce":"{nonce}","sticker_ids":[],"type":0,"attachments":[{{"id":"0","filename":"{FILE_NAME}","uploaded_filename":{},"duration_secs":{:.2},"waveform":"{}"}}]}}"#,
      quoted(&uploaded),
      audio.seconds,
      audio.waveform
   );
   discord(WriteMethod::Post, format!("/channels/{channel}/messages"), message).await?;
   Ok(())
}

fn shape() -> CommandShape {
   CommandShape::Options(vec![
      CommandOption {
         name: "file".to_owned(),
         description: "An Ogg Opus audio file, like one saved from a voice recorder app".to_owned(),
         kind: OptionKind::Attachment,
         required: true,
         ..Default::default()
      },
      CommandOption {
         name: "silent".to_owned(),
         description: "Send it without a notification".to_owned(),
         kind: OptionKind::Boolean,
         required: false,
         ..Default::default()
      },
   ])
}

struct VoiceMessages;

#[velacord_sdk::plugin(
   grants: [discord_write, http],
   description: "Sends an audio file as a real voice message with /voicemessage",
   warning: "Uploads the audio file you pick to Discord and sends it as a voice message. No other service is contacted",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for VoiceMessages {
   async fn init() -> Result<(), String> {
      let command = declare_command(
         0,
         "voicemessage",
         "Sends an Ogg Opus audio file as a voice message",
         None,
         &shape(),
      )
      .map_err(|err| format!("no /voicemessage: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn invoked(_tag: u32, invocation: Invocation, place: Place) -> Outcome {
      let Some(channel) = place.channel else {
         toast("Open a channel first");
         return Outcome::None;
      };
      let mut file = None;
      let mut silent = false;
      for argument in invocation.arguments {
         match argument.value {
            OptionValue::Attachment(found) => file = Some(found),
            OptionValue::Boolean(flag) if argument.name == "silent" => silent = flag,
            _ => {},
         }
      }
      let Some(file) = file else {
         toast("Pick an audio file to send");
         return Outcome::None;
      };
      let audio = match inspect(&file.bytes) {
         Ok(audio) => audio,
         Err(reason) => {
            toast(reason);
            return Outcome::Reply(format!("{reason}. Voice messages need an .ogg file with Opus audio."));
         },
      };
      toast("Sending voice message");
      match send_voice(channel, file.bytes, &audio, silent).await {
         Ok(()) => {
            toast("Voice message sent");
            Outcome::None
         },
         Err(reason) => {
            write(Level::Warn, &format!("voice message: {reason}"));
            toast(&format!("Couldn't send the voice message. {reason}"));
            Outcome::None
         },
      }
   }
}
