use std::cell::RefCell;

use exports::velacord::plugin::discord_write_handler::RequestVerdict;
use velacord::plugin::{
   discord::{
      Endpoint,
      Interceptor,
      Method,
      Pattern,
      Request,
      Route,
   },
   discord_write::intercept_requests,
   entities::Body,
   host::now,
   json::Value,
   log::{
      Level,
      write,
   },
   system::random_bytes,
   ui::toast,
};
use velacord_sdk::Api;

const LONGEST_NAME: usize = 32;
const LONGEST_ENDING: usize = 10;
const FALLBACK_NAME: &str = "image";
const SPOILER: &str = "SPOILER_";
const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
const FILE_LISTS: [&str; 2] = ["files", "attachments"];
const NESTED: [&str; 2] = ["message", "data"];

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Upload,
   Message,
   ForumPost,
   Command,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum MethodKind {
   #[choice(value = "random", label = "Random characters")]
   Random,
   #[choice(value = "consistent", label = "Consistent name")]
   Consistent,
   #[choice(value = "timestamp", label = "Timestamp")]
   Timestamp,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "method",
      title = "Anonymising method",
      description = "What the new names look like",
      default = MethodKind::Random
   )]
   method:            MethodKind,
   #[setting(
      key = "randomisedLength",
      title = "Random characters length",
      description = "How many random letters and numbers a name gets, from 1 to 32",
      default = 10.0
   )]
   randomised_length: f64,
   #[setting(
      key = "consistent",
      title = "Consistent name",
      description = "The name every file gets when you picked Consistent name above",
      default = "image"
   )]
   consistent:        String,
   #[setting(
      key = "prefix",
      title = "Prefix",
      description = "Every name starts with this. Only A to Z, numbers, - and _ are used",
      default = ""
   )]
   prefix:            String,
}

thread_local! {
   static INTERCEPTORS: RefCell<Vec<Interceptor>> = const { RefCell::new(Vec::new()) };
}

fn plain(typed: &str) -> String {
   typed
      .chars()
      .filter(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '-' | '_'))
      .collect()
}

fn random_name(length: usize) -> String {
   random_bytes(u32::try_from(length).unwrap_or(1))
      .into_iter()
      .map(|byte| char::from(LETTERS[usize::from(byte) % LETTERS.len()]))
      .collect()
}

fn ending(name: &str) -> &str {
   let Some(dot) = name.rfind('.') else {
      return "";
   };
   let last = &name[dot + 1..];
   if last.is_empty() || last.len() > LONGEST_ENDING || !last.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
      return "";
   }
   if name[..dot].to_ascii_lowercase().ends_with(".tar") {
      &name[dot - ".tar".len()..]
   } else {
      &name[dot..]
   }
}

fn new_name(old: &str, options: &Options) -> String {
   let spoiler = if old.starts_with(SPOILER) { SPOILER } else { "" };
   let name = match options.method {
      MethodKind::Random => random_name((options.randomised_length.round() as usize).clamp(1, LONGEST_NAME)),
      MethodKind::Timestamp => now().to_string(),
      MethodKind::Consistent => {
         match plain(&options.consistent) {
            empty if empty.is_empty() => FALLBACK_NAME.to_owned(),
            name => name,
         }
      },
   };
   format!("{spoiler}{}{name}{}", plain(&options.prefix), ending(old))
}

fn rename(file: &Value, options: &Options) -> bool {
   let Some(old) = file.get("filename").and_then(|name| name.text()) else {
      return true;
   };
   let has_title = file.get("title").is_some();
   file.set("filename", &new_name(&old, options).to_json()) && (!has_title || file.remove("title"))
}

fn files_in(root: &Value) -> Vec<Value> {
   let nested = NESTED.iter().filter_map(|key| root.get(key)).collect::<Vec<_>>();
   std::iter::once(root)
      .chain(&nested)
      .flat_map(|object| FILE_LISTS.iter().filter_map(|key| object.get(key)))
      .flat_map(|list| list.items())
      .collect()
}

fn path(prefix: &str, suffix: Option<&str>) -> Endpoint {
   Endpoint::Path(Pattern {
      prefix: prefix.to_owned(),
      suffix: suffix.map(str::to_owned),
   })
}

struct AnonymiseFileNames;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [discord_write],
   description: "Gives every file you upload a new name before it is sent, so the old name stays with you. The ending stays the same",
   version: "1.2.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for AnonymiseFileNames {
   async fn init() -> Result<(), String> {
      let routes = [
         (Hook::Upload, Api::Attachments.into()),
         (Hook::Message, Api::Messages.into()),
         (Hook::ForumPost, path("/channels/", Some("/threads"))),
         (Hook::Command, path("/interactions", None)),
      ];
      let interceptors = routes
         .into_iter()
         .map(|(hook, endpoint)| {
            intercept_requests(hook.into(), &Route {
               method: Some(Method::Post),
               endpoint,
            })
         })
         .collect();
      INTERCEPTORS.set(interceptors);
      Ok(())
   }

   fn discord_request(_tag: Hook, _request: Request, body: &Body) -> RequestVerdict {
      let Some(root) = body.json() else {
         return RequestVerdict::Keep;
      };
      let files = files_in(&root);
      if files.is_empty() {
         return RequestVerdict::Keep;
      }
      let options = Options::load();
      let renamed = files.iter().filter(|file| rename(file, &options)).count();
      if renamed < files.len() {
         write(Level::Warn, "anonymise-file-names: a file could not be renamed, so it was not sent");
         toast("Your file was not sent, because its name could not be changed");
         return RequestVerdict::Drop;
      }
      RequestVerdict::Keep
   }
}
