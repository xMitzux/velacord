use std::cell::RefCell;

use velacord::plugin::{
   commands::{
      Branch,
      Command,
      CommandOption,
      CommandShape,
      Invocation,
      OptionKind,
      OptionValue,
      Outcome,
      Subcommand,
      Suggestion,
      declare_command,
   },
   discord::get,
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   host::now,
   json::Value,
   log::{
      Level,
      write,
   },
   storage,
   types::Place,
   ui::toast,
};

const SETTINGS_PATH: &str = "/users/@me/settings-proto/1";
const STATUS_FIELD: u64 = 11;
const PRESETS_KEY: &str = "presets";
const LONGEST_NAME: usize = 32;
const MOST_SUGGESTIONS: usize = 25;

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Preset {
   name:       String,
   status:     String,
   text:       Option<String>,
   emoji_id:   Option<String>,
   emoji_name: Option<String>,
}

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn decode_base64(text: &str) -> Option<Vec<u8>> {
   let mut out = Vec::with_capacity(text.len() * 3 / 4);
   let mut buffer = 0u32;
   let mut bits = 0;
   for byte in text.bytes() {
      if byte == b'=' {
         break;
      }
      let value = match byte {
         b'A'..=b'Z' => byte - b'A',
         b'a'..=b'z' => byte - b'a' + 26,
         b'0'..=b'9' => byte - b'0' + 52,
         b'+' | b'-' => 62,
         b'/' | b'_' => 63,
         b'\n' | b'\r' | b' ' => continue,
         _ => return None,
      };
      buffer = (buffer << 6) | u32::from(value);
      bits += 6;
      if bits >= 8 {
         bits -= 8;
         out.push(u8::try_from((buffer >> bits) & 0xFF).ok()?);
      }
   }
   Some(out)
}

fn encode_base64(bytes: &[u8]) -> String {
   let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
   for chunk in bytes.chunks(3) {
      let joined = chunk
         .iter()
         .enumerate()
         .fold(0u32, |acc, (at, byte)| acc | (u32::from(*byte) << (16 - 8 * at)));
      for at in 0..4 {
         if at <= chunk.len() {
            let index = (joined >> (18 - 6 * at)) & 0x3F;
            out.push(char::from(ALPHABET[index as usize]));
         } else {
            out.push('=');
         }
      }
   }
   out
}

fn varint(bytes: &[u8], at: &mut usize) -> Option<u64> {
   let mut value = 0u64;
   for shift in (0..64).step_by(7) {
      let byte = *bytes.get(*at)?;
      *at += 1;
      value |= u64::from(byte & 0x7F) << shift;
      if byte & 0x80 == 0 {
         return Some(value);
      }
   }
   None
}

enum Wire<'a> {
   Number(u64),
   Bytes(&'a [u8]),
}

fn fields(bytes: &[u8]) -> Option<Vec<(u64, Wire<'_>)>> {
   let mut at = 0;
   let mut found = Vec::new();
   while at < bytes.len() {
      let key = varint(bytes, &mut at)?;
      let (number, wire) = (key >> 3, key & 7);
      match wire {
         0 => found.push((number, Wire::Number(varint(bytes, &mut at)?))),
         1 => {
            let raw = bytes.get(at..at + 8)?;
            found.push((number, Wire::Number(u64::from_le_bytes(raw.try_into().ok()?))));
            at += 8;
         },
         2 => {
            let length = usize::try_from(varint(bytes, &mut at)?).ok()?;
            let end = at.checked_add(length)?;
            found.push((number, Wire::Bytes(bytes.get(at..end)?)));
            at = end;
         },
         5 => at += 4,
         _ => return None,
      }
   }
   Some(found)
}

fn bytes_of<'a>(list: &[(u64, Wire<'a>)], wanted: u64) -> Option<&'a [u8]> {
   list.iter().rev().find_map(|(number, wire)| {
      match wire {
         Wire::Bytes(body) if *number == wanted => Some(*body),
         _ => None,
      }
   })
}

fn number_of(list: &[(u64, Wire<'_>)], wanted: u64) -> Option<u64> {
   list.iter().rev().find_map(|(number, wire)| {
      match wire {
         Wire::Number(value) if *number == wanted => Some(*value),
         _ => None,
      }
   })
}

fn text_of(list: &[(u64, Wire<'_>)], wanted: u64) -> Option<String> {
   bytes_of(list, wanted)
      .map(|body| String::from_utf8_lossy(body).into_owned())
      .filter(|text| !text.is_empty())
}

struct Current {
   status:     String,
   text:       Option<String>,
   emoji_id:   Option<String>,
   emoji_name: Option<String>,
}

fn read_current(proto: &str) -> Option<Current> {
   let bytes = decode_base64(proto)?;
   let top = fields(&bytes)?;
   let Some(settings) = bytes_of(&top, STATUS_FIELD) else {
      return Some(Current {
         status:     "online".to_owned(),
         text:       None,
         emoji_id:   None,
         emoji_name: None,
      });
   };
   let settings = fields(settings)?;
   let status = bytes_of(&settings, 1)
      .and_then(fields)
      .and_then(|wrapper| text_of(&wrapper, 1))
      .unwrap_or_else(|| "online".to_owned());
   let custom = bytes_of(&settings, 2).and_then(fields).unwrap_or_default();
   let expires = number_of(&custom, 4).unwrap_or(0);
   let expired = expires != 0 && expires <= now();
   let (text, emoji_id, emoji_name) = if expired {
      (None, None, None)
   } else {
      (
         text_of(&custom, 1),
         number_of(&custom, 2).filter(|id| *id != 0).map(|id| id.to_string()),
         text_of(&custom, 3),
      )
   };
   Some(Current {
      status,
      text,
      emoji_id,
      emoji_name,
   })
}

fn push_varint(out: &mut Vec<u8>, mut value: u64) {
   loop {
      let byte = u8::try_from(value & 0x7F).unwrap_or(0);
      value >>= 7;
      if value == 0 {
         out.push(byte);
         return;
      }
      out.push(byte | 0x80);
   }
}

fn length_delimited(out: &mut Vec<u8>, number: u64, body: &[u8]) {
   push_varint(out, (number << 3) | 2);
   push_varint(out, body.len() as u64);
   out.extend_from_slice(body);
}

fn fixed64(out: &mut Vec<u8>, number: u64, value: u64) {
   push_varint(out, (number << 3) | 1);
   out.extend_from_slice(&value.to_le_bytes());
}

fn preset_proto(preset: &Preset) -> String {
   let mut wrapper = Vec::new();
   length_delimited(&mut wrapper, 1, preset.status.as_bytes());
   let mut custom = Vec::new();
   let has_custom = preset.text.is_some() || preset.emoji_id.is_some() || preset.emoji_name.is_some();
   if has_custom {
      if let Some(text) = &preset.text {
         length_delimited(&mut custom, 1, text.as_bytes());
      }
      if let Some(id) = preset.emoji_id.as_ref().and_then(|id| id.parse::<u64>().ok()) {
         fixed64(&mut custom, 2, id);
      }
      if let Some(name) = &preset.emoji_name {
         length_delimited(&mut custom, 3, name.as_bytes());
      }
   } else {
      fixed64(&mut custom, 4, now().max(1));
   }
   let mut settings = Vec::new();
   length_delimited(&mut settings, 1, &wrapper);
   length_delimited(&mut settings, 2, &custom);
   let mut top = Vec::new();
   length_delimited(&mut top, STATUS_FIELD, &settings);
   encode_base64(&top)
}

fn label(status: &str) -> &str {
   match status {
      "dnd" => "Do Not Disturb",
      "idle" => "Idle",
      "invisible" => "Invisible",
      "online" => "Online",
      other => other,
   }
}

fn summary(preset: &Preset) -> String {
   let emoji = preset
      .emoji_name
      .as_ref()
      .map(|name| if preset.emoji_id.is_some() { format!(":{name}:") } else { name.clone() });
   let custom = [emoji, preset.text.clone()]
      .into_iter()
      .flatten()
      .collect::<Vec<_>>()
      .join(" ");
   if custom.is_empty() {
      label(&preset.status).to_owned()
   } else {
      format!("{} · {custom}", label(&preset.status))
   }
}

fn load_presets() -> Vec<Preset> {
   storage::get(PRESETS_KEY)
      .and_then(|text| Value::parse(&text))
      .and_then(Vec::<Preset>::from_json)
      .unwrap_or_default()
}

fn save_presets(presets: &[Preset]) -> bool {
   match storage::set(PRESETS_KEY, &presets.to_vec().to_json()) {
      Ok(()) => true,
      Err(err) => {
         write(Level::Warn, &format!("status-presets: not saved: {err:?}"));
         false
      },
   }
}

fn same_name(left: &str, right: &str) -> bool {
   left.trim().eq_ignore_ascii_case(right.trim())
}

async fn fetch_current() -> Option<Current> {
   let response = get(SETTINGS_PATH.to_owned()).await.ok()?;
   if !(200..300).contains(&response.status) {
      write(Level::Warn, &format!("status-presets: settings returned {}", response.status));
      return None;
   }
   let proto = Value::parse(&response.body)?.get("settings")?.text()?;
   read_current(&proto)
}

async fn save(name: String) {
   let name = name.trim().chars().take(LONGEST_NAME).collect::<String>();
   if name.is_empty() {
      toast("Give the preset a name");
      return;
   }
   let Some(current) = fetch_current().await else {
      toast("Couldn't read your current status. Try again in a moment.");
      return;
   };
   let preset = Preset {
      name: name.clone(),
      status: current.status,
      text: current.text,
      emoji_id: current.emoji_id,
      emoji_name: current.emoji_name,
   };
   let mut presets = load_presets();
   let replaced = presets.iter().any(|old| same_name(&old.name, &name));
   presets.retain(|old| !same_name(&old.name, &name));
   let shown = summary(&preset);
   presets.push(preset);
   presets.sort_by_key(|preset| preset.name.to_lowercase());
   if !save_presets(&presets) {
      toast("Couldn't save the preset");
   } else if replaced {
      toast(&format!("Updated \"{name}\": {shown}"));
   } else {
      toast(&format!("Saved \"{name}\": {shown}"));
   }
}

async fn apply(name: String) {
   let Some(preset) = load_presets().into_iter().find(|preset| same_name(&preset.name, &name)) else {
      toast("There is no preset with that name");
      return;
   };
   let body = format!("{{\"settings\":\"{}\"}}", preset_proto(&preset));
   let result = send(Write {
      method: WriteMethod::Patch,
      path:   SETTINGS_PATH.to_owned(),
      body:   Some(body),
   })
   .await;
   match result {
      Ok(response) if (200..300).contains(&response.status) => {
         toast(&format!("Status set to \"{}\": {}", preset.name, summary(&preset)));
      },
      Ok(response) => {
         write(Level::Warn, &format!("status-presets: HTTP {}", response.status));
         toast("Discord didn't accept that status. Try again in a moment.");
      },
      Err(err) => {
         write(Level::Warn, &format!("status-presets: {err:?}"));
         toast("Couldn't reach Discord to change your status");
      },
   }
}

fn delete(name: &str) {
   let mut presets = load_presets();
   let before = presets.len();
   presets.retain(|preset| !same_name(&preset.name, name));
   if presets.len() == before {
      toast("There is no preset with that name");
   } else if save_presets(&presets) {
      toast(&format!("Deleted \"{}\"", name.trim()));
   } else {
      toast("Couldn't delete the preset");
   }
}

fn list() -> Outcome {
   let presets = load_presets();
   if presets.is_empty() {
      toast("No status presets yet");
      return Outcome::Reply("You have no status presets yet. Save your current status with /statuspreset save.".to_owned());
   }
   toast(&format!("{} status presets", presets.len()));
   let lines = presets
      .iter()
      .map(|preset| format!("**{}**: {}", preset.name, summary(preset)))
      .collect::<Vec<_>>()
      .join("\n");
   Outcome::Reply(lines)
}

fn name_option(description: &str, autocomplete: bool) -> CommandOption {
   CommandOption {
      name: "name".to_owned(),
      description: description.to_owned(),
      kind: OptionKind::Text,
      required: true,
      max_length: Some(LONGEST_NAME as u32),
      autocomplete,
      ..Default::default()
   }
}

fn shape() -> CommandShape {
   let leaf = |name: &str, description: &str, options: Vec<CommandOption>| {
      Branch::Subcommand(Subcommand {
         name: name.to_owned(),
         description: description.to_owned(),
         options,
      })
   };
   CommandShape::Subcommands(vec![
      leaf("save", "Saves your current status and custom status as a preset", vec![name_option(
         "A name for this preset",
         false,
      )]),
      leaf("load", "Sets your status from a saved preset", vec![name_option("The preset to use", true)]),
      leaf("delete", "Deletes a saved preset", vec![name_option("The preset to delete", true)]),
      leaf("list", "Lists your saved presets", Vec::new()),
   ])
}

fn name_argument(invocation: &Invocation) -> String {
   invocation
      .arguments
      .iter()
      .find_map(|argument| {
         match &argument.value {
            OptionValue::Text(text) if argument.name == "name" => Some(text.clone()),
            _ => None,
         }
      })
      .unwrap_or_default()
}

struct StatusPresets;

#[velacord_sdk::plugin(
   grants: [discord_write],
   description: "Saves your status and custom status as presets you can switch back to with /statuspreset",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for StatusPresets {
   async fn init() -> Result<(), String> {
      let command = declare_command(0, "statuspreset", "Saves and loads status presets", None, &shape())
         .map_err(|_| "The /statuspreset command could not be added".to_owned())?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn invoked(_tag: u32, invocation: Invocation, _place: Place) -> Outcome {
      let name = name_argument(&invocation);
      match invocation.path.last().map(String::as_str) {
         Some("save") => save(name).await,
         Some("load") => apply(name).await,
         Some("delete") => delete(&name),
         Some("list") => return list(),
         _ => toast("Pick save, load, delete or list"),
      }
      Outcome::None
   }

   async fn option_suggestions(
      _tag: u32,
      _invocation: Invocation,
      _option: String,
      typed: String,
      _place: Place,
   ) -> Vec<Suggestion> {
      let typed = typed.trim().to_lowercase();
      load_presets()
         .into_iter()
         .filter(|preset| preset.name.to_lowercase().contains(&typed))
         .take(MOST_SUGGESTIONS)
         .map(|preset| {
            Suggestion {
               label: format!("{} ({})", preset.name, summary(&preset)),
               value: preset.name,
            }
         })
         .collect()
   }
}
