use std::cell::RefCell;

use velacord_sdk::{
   ToJson as _,
   Tree,
   Verdict,
   app,
   desktop,
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
      Target,
   },
   screen,
};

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

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Naming {
   #[offer(value = "random", label = "Random characters")]
   Random,
   #[offer(value = "consistent", label = "Consistent name")]
   Consistent,
   #[offer(value = "timestamp", label = "Timestamp")]
   Timestamp,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      title = "Anonymising method",
      about = "What the new names look like",
      key = "method",
      usual = Naming::Random
   )]
   method:            Naming,
   #[option(
      key = "randomisedLength",
      title = "Random characters length",
      about = "How many random letters and numbers a name gets, from 1 to 32",
      usual = 10.0
   )]
   randomised_length: f64,
   #[option(
      key = "consistent",
      title = "Consistent name",
      about = "The name every file gets when you picked Consistent name above",
      usual = "image"
   )]
   consistent:        String,
   #[option(
      key = "prefix",
      title = "Prefix",
      about = "Every name starts with this. Only A to Z, numbers, - and _ are used",
      usual = ""
   )]
   prefix:            String,
}

thread_local! {
   static INTERCEPTORS: RefCell<Vec<rest::Watch>> = const { RefCell::new(Vec::new()) };
}

fn plain(typed: &str) -> String {
   typed
      .chars()
      .filter(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '-' | '_'))
      .collect()
}

fn random_name(length: usize) -> String {
   desktop::random(u32::try_from(length).unwrap_or(1))
      .into_iter()
      .map(|byte| char::from(LETTERS[usize::from(byte) % LETTERS.len()]))
      .collect()
}

fn ending(name: &str) -> &str {
   let Some(dot) = name.rfind('.') else {
      return "";
   };
   let last = &name[dot + 1..];
   if last.is_empty()
      || last.len() > LONGEST_ENDING
      || !last.bytes().all(|byte| byte.is_ascii_alphanumeric())
   {
      return "";
   }
   if name[..dot].to_ascii_lowercase().ends_with(".tar") {
      &name[dot - ".tar".len()..]
   } else {
      &name[dot..]
   }
}

fn new_name(old: &str, options: &Options) -> String {
   let spoiler = if old.starts_with(SPOILER) {
      SPOILER
   } else {
      ""
   };
   let name = match options.method {
      Naming::Random => {
         random_name((options.randomised_length.round() as usize).clamp(1, LONGEST_NAME))
      },
      Naming::Timestamp => app::clock().to_string(),
      Naming::Consistent => {
         match plain(&options.consistent) {
            empty if empty.is_empty() => FALLBACK_NAME.to_owned(),
            name => name,
         }
      },
   };
   format!("{spoiler}{}{name}{}", plain(&options.prefix), ending(old))
}

fn rename(file: &Tree, options: &Options) -> bool {
   let Some(old) = file.text("filename") else {
      return true;
   };
   let has_title = file.at("title").is_some();
   file.change("filename", &new_name(&old, options).to_json())
      && (!has_title || file.leave_out("title"))
}

fn files_in(root: &Tree) -> Vec<Tree> {
   let nested = NESTED
      .iter()
      .filter_map(|key| root.field(key))
      .collect::<Vec<_>>();
   std::iter::once(root)
      .chain(&nested)
      .flat_map(|object| FILE_LISTS.iter().filter_map(|key| object.field(key)))
      .flat_map(|list| list.items())
      .collect()
}

fn path(prefix: &str, suffix: Option<&str>) -> Target {
   Target::under(prefix, suffix)
}

struct AnonymiseFileNames;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Gives every file you upload a new name before it is sent, so the old name stays with you. The ending stays the same",
   version: "1.2.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for AnonymiseFileNames {
   async fn start() -> Result<(), String> {
      let routes = [
         (Hook::Upload, Endpoint::Attachments.into()),
         (Hook::Message, Endpoint::Messages.into()),
         (Hook::ForumPost, path("/channels/", Some("/threads"))),
         (Hook::Command, path("/interactions", None)),
      ];
      let interceptors = routes
         .into_iter()
         .map(|(hook, endpoint)| rest::hold_requests(hook, &Route::to(endpoint).only(Method::Post)))
         .collect();
      INTERCEPTORS.set(interceptors);
      Ok(())
   }

   fn asked(_tag: Hook, _request: Request, body: &Tree) -> Verdict {
      let Some(root) = body.at("") else {
         return Verdict::Keep;
      };
      let files = files_in(&root);
      if files.is_empty() {
         return Verdict::Keep;
      }
      let options = Options::load();
      let renamed = files.iter().filter(|file| rename(file, &options)).count();
      if renamed < files.len() {
         app::warn("anonymise-file-names: a file could not be renamed, so it was not sent");
         screen::toast("Your file was not sent, because its name could not be changed");
         return Verdict::Drop;
      }
      Verdict::Keep
   }
}
