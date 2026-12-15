use std::cell::{
   Cell,
   RefCell,
};

use exports::velacord::plugin::discord_write_handler;
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Route,
   },
   discord_write::intercept_requests,
   entities::Body,
   host::now,
   log::{
      Level,
      write,
   },
};
use velacord_sdk::Api;

const ALPHABET: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
const MAX_PART_LEN: usize = 64;

#[derive(Clone, Copy, velacord_sdk::Tag)]
enum Hook {
   Upload,
   Message,
   Edit,
}

#[derive(Clone, Copy, velacord_sdk::Choice)]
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
      description = "How uploaded file names are generated",
      default = MethodKind::Random
   )]
   method:            MethodKind,
   #[setting(
      key = "randomisedLength",
      title = "Random characters length",
      description = "Length of the random name when using random characters (1 to 32)",
      default = 10.0
   )]
   randomised_length: f64,
   #[setting(
      key = "consistent",
      title = "Consistent name",
      description = "File name used when the consistent method is selected",
      default = "image"
   )]
   consistent:        String,
   #[setting(
      key = "prefix",
      title = "Prefix",
      description = "Optional prefix added before the generated name",
      default = ""
   )]
   prefix:            String,
}

thread_local! {
   static SEED: Cell<u64> = const { Cell::new(0) };
   static LAST_TIMESTAMP: Cell<u64> = const { Cell::new(0) };
   static HOOKS: RefCell<Vec<Interceptor>> = const { RefCell::new(Vec::new()) };
}

struct Rng {
   state: u64,
}

impl Rng {
   fn new() -> Self {
      let state = SEED.with(|seed| {
         let existing = seed.get();
         if existing != 0 {
            return existing;
         }
         let mut z = now().wrapping_add(0x9E37_79B9_7F4A_7C15);
         z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
         z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
         let mixed = (z ^ (z >> 31)) | 1;
         seed.set(mixed);
         mixed
      });
      Self { state }
   }

   fn next(&mut self) -> u64 {
      let mut x = self.state;
      x ^= x << 13;
      x ^= x >> 7;
      x ^= x << 17;
      self.state = x;
      SEED.with(|seed| seed.set(x));
      x
   }
}

fn next_timestamp() -> u64 {
   LAST_TIMESTAMP.with(|last| {
      let next = now().max(last.get().saturating_add(1));
      last.set(next);
      next
   })
}

const fn random_length(raw: f64) -> usize {
   if !raw.is_finite() {
      return 10;
   }
   #[expect(
      clippy::cast_possible_truncation,
      clippy::cast_sign_loss,
      reason = "clamped to 1..=32 first"
   )]
   let len = raw.round().clamp(1.0, 32.0) as usize;
   len
}

fn random_chars(len: usize, rng: &mut Rng) -> String {
   let mut out = String::with_capacity(len);
   for _ in 0..len {
      let idx = usize::try_from(rng.next() % 36).unwrap_or(0);
      out.push(ALPHABET[idx] as char);
   }
   out
}

fn sanitize_part(raw: &str) -> String {
   raw.chars()
      .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
      .take(MAX_PART_LEN)
      .collect()
}

fn extension(filename: &str) -> Option<&str> {
   let dot = filename.rfind('.')?;
   let tail = &filename[dot + 1..];
   if tail.is_empty() || tail.len() > 16 || !tail.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
      return None;
   }
   let start = if dot >= 4 && filename.as_bytes()[dot - 4..dot].eq_ignore_ascii_case(b".tar") {
      dot - 4
   } else {
      dot
   };
   Some(&filename[start..])
}

fn anonymise(filename: &str, options: &Options, rng: &mut Rng) -> String {
   let suffix = extension(filename)
      .filter(|suffix| !filename.starts_with(suffix))
      .unwrap_or("");
   let prefix = sanitize_part(&options.prefix);
   match options.method {
      MethodKind::Random => {
         let len = random_length(options.randomised_length);
         let random = random_chars(len, rng);
         format!("{prefix}{random}{suffix}")
      },
      MethodKind::Consistent => {
         let consistent = sanitize_part(&options.consistent);
         let base = if consistent.is_empty() {
            "image"
         } else {
            consistent.as_str()
         };
         format!("{prefix}{base}{suffix}")
      },
      MethodKind::Timestamp => format!("{prefix}{}{suffix}", next_timestamp()),
   }
}

fn anonymise_attachments(body: &Body, options: &Options, rng: &mut Rng) {
   for attachment in body.uploads() {
      let Some(filename) = attachment.filename() else {
         continue;
      };
      if filename.is_empty() {
         continue;
      }
      let new = anonymise(&filename, options, rng);
      if let Err(err) = attachment.set_filename(&new) {
         write(Level::Warn, &format!("a file kept its real name: {err:?}"));
      }
   }
}

fn rename_message_attachments(body: &Body) {
   for message in body.messages() {
      for attachment in message.attachments() {
         let Some(uploaded) = attachment.uploaded_filename() else {
            continue;
         };
         let Some(filename) = attachment.filename() else {
            continue;
         };
         let Some(name) = uploaded
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
         else {
            continue;
         };
         if filename == name && attachment.title().is_none() {
            continue;
         }
         if attachment.set_filename(name).is_ok() {
            if let Err(err) = attachment.clear_title() {
            write(Level::Warn, &format!("a file kept its title: {err:?}"));
         }
         }
      }
   }
}

struct AnonymiseFileNames;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [discord_write],
   description: "Anonymises filenames of uploaded attachments while keeping their extensions",
   version: "1.2.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for AnonymiseFileNames {
   async fn init() -> Result<(), String> {
      let upload = intercept_requests(Hook::Upload.into(), &Route {
         method:   Some(Method::Post),
         endpoint: Api::Attachments.into(),
      });
      let message = intercept_requests(Hook::Message.into(), &Route {
         method:   Some(Method::Post),
         endpoint: Api::Messages.into(),
      });
      let edit = intercept_requests(Hook::Edit.into(), &Route {
         method:   Some(Method::Patch),
         endpoint: Api::Message.into(),
      });
      HOOKS.set(vec![upload, message, edit]);
      Ok(())
   }

   fn discord_request(
      tag: Hook,
      _request: Request,
      body: &Body,
   ) -> discord_write_handler::RequestVerdict {
      match tag {
         Hook::Upload => {
            let options = Options::load();
            let mut rng = Rng::new();
            anonymise_attachments(body, &options, &mut rng);
         },
         Hook::Message | Hook::Edit => {
            rename_message_attachments(body);
         },
      }
      discord_write_handler::RequestVerdict::Keep
   }
}
