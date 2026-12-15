use std::cell::RefCell;

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Response,
      Route,
   },
   discord_write::intercept_responses,
   entities::Body,
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   rewrite::{
      intercept,
      set_raw_json,
   },
   ui::toast,
};
use velacord_sdk::{
   Api,
   Event,
};

const PROXY_HOST: &str = "media.discordapp.net";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Quality {
   #[choice(value = "sharp", label = "Sharp images, still resized to fit")]
   Sharp,
   #[choice(value = "original", label = "Original files, may use more data")]
   Original,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "quality",
      title = "Image quality",
      description = "Original files load the image exactly as it was uploaded. Animated images then always play.",
      default = Quality::Sharp
   )]
   quality: Quality,
}

struct Held {
   _gateway: Vec<Subscription>,
   _rest:    Vec<Interceptor>,
}

thread_local! {
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
}

fn text_of(value: &Value, key: &str) -> Option<String> {
   value.get(key).and_then(|text| text.text())
}

fn quoted(text: &str) -> String {
   let mut out = String::with_capacity(text.len() + 2);
   out.push('"');
   for character in text.chars() {
      match character {
         '"' => out.push_str("\\\""),
         '\\' => out.push_str("\\\\"),
         '\n' => out.push_str("\\n"),
         '\r' => out.push_str("\\r"),
         '\t' => out.push_str("\\t"),
         control if u32::from(control) < 0x20 => {
            out.push_str(&format!("\\u{:04x}", u32::from(control)));
         },
         other => out.push(other),
      }
   }
   out.push('"');
   out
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

fn is_image(attachment: &Value) -> bool {
   text_of(attachment, "content_type").is_some_and(|kind| kind.starts_with("image/"))
}

fn better_attachment(attachment: &Value, quality: Quality) -> bool {
   if !is_image(attachment) {
      return false;
   }
   let Some(proxy) = text_of(attachment, "proxy_url") else {
      return false;
   };
   let wanted = match quality {
      Quality::Original => text_of(attachment, "url").filter(|url| *url != proxy),
      Quality::Sharp => lossless(&proxy),
   };
   wanted.is_some_and(|url| attachment.set("proxy_url", &quoted(&url)))
}

fn better_media(embed: &Value, key: &str) -> bool {
   let Some(media) = embed.get(key) else {
      return false;
   };
   let Some(url) = text_of(&media, "proxy_url").and_then(|proxy| lossless(&proxy)) else {
      return false;
   };
   media.set("proxy_url", &quoted(&url)) && embed.set(key, &media.to_text())
}

fn rebuilt_list(message: &Value, key: &str, change: impl Fn(&Value) -> bool) -> bool {
   let Some(list) = message.get(key).filter(|list| list.kind() == Kind::Array) else {
      return false;
   };
   let items = list.items();
   let mut changed = false;
   for item in &items {
      changed |= change(item);
   }
   if !changed {
      return false;
   }
   let joined = items.iter().map(Value::to_text).collect::<Vec<_>>().join(",");
   message.set(key, &format!("[{joined}]"))
}

fn improve(message: &Value, quality: Quality) -> bool {
   let attachments = rebuilt_list(message, "attachments", |attachment| {
      better_attachment(attachment, quality)
   });
   let embeds = rebuilt_list(message, "embeds", |embed| {
      let image = better_media(embed, "image");
      let thumbnail = better_media(embed, "thumbnail");
      image || thumbnail
   });
   attachments || embeds
}

fn improve_page(body: &Value, quality: Quality) -> Option<String> {
   match body.kind() {
      Kind::Array => {
         let messages = body.items();
         let mut changed = false;
         for message in &messages {
            changed |= improve(message, quality);
         }
         changed.then(|| {
            let joined = messages.iter().map(Value::to_text).collect::<Vec<_>>().join(",");
            format!("[{joined}]")
         })
      },
      Kind::Object if body.get("messages").is_some() => {
         let groups = body.get("messages")?.items();
         let mut changed = false;
         let rebuilt = groups
            .iter()
            .map(|group| {
               let messages = group.items();
               for message in &messages {
                  changed |= improve(message, quality);
               }
               let joined = messages.iter().map(Value::to_text).collect::<Vec<_>>().join(",");
               format!("[{joined}]")
            })
            .collect::<Vec<_>>();
         (changed && body.set("messages", &format!("[{}]", rebuilt.join(","))))
            .then(|| body.to_text())
      },
      Kind::Object => improve(body, quality).then(|| body.to_text()),
      _ => None,
   }
}

struct FixImagesQuality;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [rewrite, discord_write],
   description: "Loads images in chat without the blurry compression, or as the original upload if you choose it",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FixImagesQuality {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let gateway = vec![
         intercept(0, Event::MessageCreate.name(), all)?,
         intercept(0, Event::MessageUpdate.name(), all)?,
      ];
      let rest = [Api::Messages, Api::Message, Api::Pins, Api::Search]
         .into_iter()
         .map(|api| {
            intercept_responses(0, &Route {
               method:   Some(Method::Get),
               endpoint: api.into(),
            })
         })
         .collect();
      HELD.set(Some(Held {
         _gateway: gateway,
         _rest:    rest,
      }));
      Ok(())
   }

   fn rewrite(_tag: u32, payload: &Payload) -> Verdict {
      let message = payload.json();
      if improve(&message, Options::load().quality)
         && let Err(err) = set_raw_json(payload, &message.to_text())
      {
         write(Level::Warn, &format!("an image was not improved: {err:?}"));
      }
      Verdict::Keep
   }

   async fn discord_rewrite_response(
      _tag: u32,
      _request: Request,
      status: u16,
      body: &Body,
   ) -> Option<Response> {
      if status != 200 {
         return None;
      }
      let json = body.json()?;
      let improved = improve_page(&json, Options::load().quality)?;
      Some(Response {
         status,
         body: improved,
      })
   }

   async fn setting_changed(_key: OptionsKey, _options: Options) {
      toast("Saved. New and reloaded messages use the new quality.");
   }
}
