use std::cell::RefCell;

use velacord_sdk::{
   Tree,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen,
};

const PROXY_HOST: &str = "media.discordapp.net";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Quality {
   #[offer(value = "sharp", label = "Sharp images, still resized to fit")]
   Sharp,
   #[offer(value = "original", label = "Original files, may use more data")]
   Original,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "quality",
      title = "Image quality",
      about = "Original files load the image exactly as it was uploaded. Animated images then always play.",
      usual = Quality::Sharp
   )]
   quality: Quality,
}

struct Held {
   _gateway: Vec<Listener>,
   _rest:    Vec<rest::Watch>,
}

thread_local! {
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
}

fn text_of(value: &Tree, key: &str) -> Option<String> {
   value.field(key).and_then(|text| text.as_text())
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

fn lossless(url: &str) -> Option<String> {
   if !url.contains(PROXY_HOST) || url.contains("quality=lossless") {
      return None;
   }
   let (base, query) = url.split_once('?').unwrap_or((url, ""));
   let mut parts = query
      .split('&')
      .filter(|part| !part.is_empty())
      .filter(|part| !part.starts_with("quality=") && !part.starts_with("format="))
      .map(str::to_owned)
      .collect::<Vec<_>>();
   parts.push("quality=lossless".to_owned());
   Some(format!("{base}?{}", parts.join("&")))
}

fn is_image(attachment: &Tree) -> bool {
   text_of(attachment, "content_type").is_some_and(|kind| kind.starts_with("image/"))
}

fn better_attachment(attachment: &Tree, quality: Quality) {
   if !is_image(attachment) {
      return;
   }
   let Some(proxy) = text_of(attachment, "proxy_url") else {
      return;
   };
   let wanted = match quality {
      Quality::Original => text_of(attachment, "url").filter(|url| *url != proxy),
      Quality::Sharp => lossless(&proxy),
   };
   if let Some(url) = wanted {
      attachment.change("proxy_url", &quoted(&url));
   }
}

fn better_media(embed: &Tree, key: &str) {
   if let Some(media) = embed.field(key)
      && let Some(url) = text_of(&media, "proxy_url").and_then(|proxy| lossless(&proxy))
   {
      media.change("proxy_url", &quoted(&url));
   }
}

fn improve(message: &Tree, quality: Quality) {
   for attachment in message.list("attachments") {
      better_attachment(&attachment, quality);
   }
   for embed in message.list("embeds") {
      better_media(&embed, "image");
      better_media(&embed, "thumbnail");
   }
}

struct FixImagesQuality;

#[velacord_sdk::plugin(
   options: Options,
   description: "Loads images in chat without the blurry compression, or as the original upload if you choose it",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FixImagesQuality {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let gateway = vec![
         events::listen_first(0u32, Event::MessageCreate, all)?,
         events::listen_first(0u32, Event::MessageUpdate, all)?,
      ];
      let rest = [
         Endpoint::Messages,
         Endpoint::Message,
         Endpoint::Pins,
         Endpoint::Search,
      ]
      .into_iter()
      .map(|api| rest::hold_answers(0u32, &Route::to(api).only(Method::Get)))
      .collect();
      HELD.set(Some(Held {
         _gateway: gateway,
         _rest:    rest,
      }));
      Ok(())
   }

   fn passes(_tag: u32, payload: &Heard) -> bool {
      improve(payload, Options::load().quality);
      true
   }

   async fn held(_tag: u32, _request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if status == 200 {
         let quality = Options::load().quality;
         for message in body.messages() {
            improve(&message, quality);
         }
      }
      None
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      screen::toast("Saved. New and reloaded messages use the new quality.");
   }
}
