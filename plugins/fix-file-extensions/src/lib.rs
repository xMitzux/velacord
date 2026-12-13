use std::cell::RefCell;

use exports::velacord::plugin::discord_write_handler::RequestVerdict;
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Route,
   },
   discord_write::intercept_requests,
   entities::{
      Attachment,
      Body,
   },
   ui::toast,
};
use velacord_sdk::Api;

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

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "announce",
      title = "Tell me when a file is renamed",
      description = "Shows a short note each time a file gets a new ending",
      default = true
   )]
   announce: bool,
}

thread_local! {
   static HOOKS: RefCell<Vec<Interceptor>> = const { RefCell::new(Vec::new()) };
   static ANNOUNCE: RefCell<Option<bool>> = const { RefCell::new(None) };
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

fn rename(attachment: &Attachment) -> Option<(String, String)> {
   let filename = attachment.filename()?;
   let fixed = fixed_name(&filename)?;
   attachment.set_filename(&fixed).ok()?;
   Some((filename, fixed))
}

fn rename_uploads(body: &Body) -> Vec<(String, String)> {
   body.uploads().iter().filter_map(rename).collect()
}

fn rename_attached(body: &Body) {
   for message in body.messages() {
      for attachment in message.attachments() {
         let _ = rename(&attachment);
      }
   }
}

fn tell(renamed: &[(String, String)]) {
   if renamed.is_empty() || !announce() {
      return;
   }
   match renamed {
      [(old, new)] => toast(&format!("Renamed {old} to {new} so it gets a preview")),
      _ => toast(&format!("Renamed {} files so they get a preview", renamed.len())),
   }
}

struct FixFileExtensions;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [discord_write],
   description: "Renames uploads with rare file endings, like .jfif or .m4v, to the common ending so Discord shows a preview",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FixFileExtensions {
   async fn init() -> Result<(), String> {
      let upload = intercept_requests(Hook::Upload.into(), &Route {
         method:   Some(Method::Post),
         endpoint: Api::Attachments.into(),
      });
      let message = intercept_requests(Hook::Message.into(), &Route {
         method:   Some(Method::Post),
         endpoint: Api::Messages.into(),
      });
      HOOKS.set(vec![upload, message]);
      Ok(())
   }

   fn discord_request(tag: Hook, _request: Request, body: &Body) -> RequestVerdict {
      tell(&rename_uploads(body));
      if matches!(tag, Hook::Message) {
         rename_attached(body);
      }
      RequestVerdict::Keep
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      ANNOUNCE.set(Some(options.announce));
      toast("Saved");
   }
}
