use velacord_sdk::{
   Tree,
   Verdict,
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen,
   stay,
};

const RENAMES: &[(&str, &str)] = &[
   ("jfif", "jpg"),
   ("jpe", "jpg"),
   ("jif", "jpg"),
   ("jfi", "jpg"),
   ("pjpeg", "jpg"),
   ("pjp", "jpg"),
   ("apng", "png"),
   ("m4v", "mp4"),
   ("qt", "mov"),
   ("movie", "mov"),
   ("oga", "ogg"),
   ("opus", "ogg"),
   ("m4b", "m4a"),
];

#[derive(Clone, Copy, velacord_sdk::Tag)]
enum Hook {
   Upload,
   Message,
}

velacord_sdk::options! {
   announce = switch(on),
      "Tell me when a file is renamed",
      "Shows a short note each time a file gets a new ending";
}

velacord_sdk::memory! {
   ANNOUNCE: Option<bool>;
}

fn announce() -> bool {
   ANNOUNCE.with_borrow_mut(|cached| *cached.get_or_insert_with(|| Options::load().announce))
}

fn fixed_name(filename: &str) -> Option<String> {
   let dot = filename.rfind('.')?;
   if dot == 0 {
      return None;
   }
   let ending = filename[dot + 1..].to_ascii_lowercase();
   let (_, common) = RENAMES.iter().find(|(rare, _)| *rare == ending)?;
   Some(format!("{}.{common}", &filename[..dot]))
}

fn rename(attachment: &Tree) -> Option<(String, String)> {
   let filename = attachment.text("filename")?;
   let fixed = fixed_name(&filename)?;
   attachment.put_text("filename", &fixed).ok()?;
   Some((filename, fixed))
}

fn rename_uploads(body: &Tree) -> Vec<(String, String)> {
   body.list("").iter().filter_map(rename).collect()
}

fn rename_attached(body: &Tree) {
   for message in body.messages() {
      for attachment in message.list("attachments") {
         let _ = rename(&attachment);
      }
   }
}

fn tell(renamed: &[(String, String)]) {
   if renamed.is_empty() || !announce() {
      return;
   }
   match renamed {
      [(old, new)] => screen::toast(&format!("Renamed {old} to {new} so it gets a preview")),
      _ => {
         screen::toast(&format!(
            "Renamed {} files so they get a preview",
            renamed.len()
         ))
      },
   }
}

struct FixFileExtensions;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Renames uploads with rare file endings, like .jfif or .m4v, to the common ending so Discord shows a preview",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FixFileExtensions {
   async fn start() -> Result<(), String> {
      stay(rest::hold_requests(
         Hook::Upload,
         &Route::to(Endpoint::Attachments).only(Method::Post),
      ));
      stay(rest::hold_requests(
         Hook::Message,
         &Route::to(Endpoint::Messages).only(Method::Post),
      ));
      Ok(())
   }

   fn asked(tag: Hook, _request: Request, body: &Tree) -> Verdict {
      tell(&rename_uploads(body));
      if matches!(tag, Hook::Message) {
         rename_attached(body);
      }
      Verdict::Keep
   }

   async fn changed(_key: OptionsKey, options: Options) {
      ANNOUNCE.set(Some(options.announce));
      screen::toast("Saved");
   }
}
