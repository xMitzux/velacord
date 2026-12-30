use velacord_sdk::{
   ToJson,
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

velacord_sdk::options! {
   quality = one_of Quality {
      *Sharp "Sharp images, still resized to fit",
      Original "Original files, may use more data",
   },
      "Image quality",
      "Original files load the image exactly as it was uploaded. Animated images then always play.";
}

struct Held {
   _gateway: Vec<Listener>,
   _rest:    Vec<rest::Watch>,
}

velacord_sdk::memory! {
   HELD: Option<Held>;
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
   attachment
      .text("content_type")
      .is_some_and(|kind| kind.starts_with("image/"))
}

fn better_attachment(attachment: &Tree, quality: Quality) {
   if !is_image(attachment) {
      return;
   }
   let Some(proxy) = attachment.text("proxy_url") else {
      return;
   };
   let wanted = match quality {
      Quality::Original => attachment.text("url").filter(|url| *url != proxy),
      Quality::Sharp => lossless(&proxy),
   };
   if let Some(url) = wanted {
      attachment.change("proxy_url", &url.to_json());
   }
}

fn better_media(embed: &Tree, key: &str) {
   if let Some(media) = embed.field(key)
      && let Some(url) = media.text("proxy_url").and_then(|proxy| lossless(&proxy))
   {
      media.change("proxy_url", &url.to_json());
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
