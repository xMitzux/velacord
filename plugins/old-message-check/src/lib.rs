mod clock;
mod history;
mod kit;

use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   host::current_user,
   log::{
      Level,
      write,
   },
   navigation::open_message,
   types::Place,
   ui::{
      ButtonStyle,
      Mounted,
      Node,
      Space,
      TextStyle,
      open_page,
      toast,
   },
};

const PLUGIN: &str = "old-message-check";
const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 2;
const JUMP_BASE: u32 = 10_000;
const AMBER: u32 = 0xFFF0_B232;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Depth {
   #[choice(value = "100", label = "Your last 100 messages")]
   Short,
   #[choice(value = "250", label = "Your last 250 messages")]
   Medium,
   #[choice(value = "500", label = "Your last 500 messages")]
   Long,
}

impl Depth {
   const fn pages(self) -> usize {
      match self {
         Self::Short => 4,
         Self::Medium => 10,
         Self::Long => 20,
      }
   }
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "depth",
      title = "How far back to check",
      description = "Older messages take longer because Discord search is slow",
      default = Depth::Medium
   )]
   depth:   Depth,
   #[setting(
      key = "private",
      title = "Your private words",
      description = "Your real name, street, school or anything else you don't want in old messages. One per line, only checked on this device",
      default = "",
      multiline
   )]
   private: String,
}

struct Finding {
   message: u64,
   channel: u64,
   what:    Vec<String>,
   excerpt: String,
}

struct Shown {
   _mounted: Mounted,
   _root:    Node,
   targets:  Vec<(u64, u64)>,
   guild:    Option<u64>,
}

thread_local! {
   static SLASH: RefCell<Option<Command>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
   static BUSY: RefCell<bool> = const { RefCell::new(false) };
}

fn looks_like_email(word: &str) -> bool {
   let word = word.trim_matches(|letter: char| !letter.is_alphanumeric());
   let Some((local, domain)) = word.split_once('@') else {
      return false;
   };
   !local.is_empty()
      && local.chars().all(|letter| letter.is_alphanumeric() || "._%+-".contains(letter))
      && domain.contains('.')
      && !domain.starts_with('.')
      && !domain.ends_with('.')
      && domain.rsplit('.').next().is_some_and(|tld| tld.len() >= 2 && tld.chars().all(char::is_alphabetic))
}

fn phone_numbers(text: &str) -> usize {
   let mut found = 0;
   let letters = text.chars().collect::<Vec<_>>();
   let mut index = 0;
   while index < letters.len() {
      let start = letters[index];
      let before_ok = index == 0 || !letters[index - 1].is_alphanumeric();
      if before_ok && (start == '+' || start == '0') {
         let mut digits = 0;
         let mut end = index;
         while end < letters.len() && (letters[end].is_ascii_digit() || " -()+".contains(letters[end])) {
            if letters[end].is_ascii_digit() {
               digits += 1;
            }
            if letters[end] == '+' && end != index {
               break;
            }
            end += 1;
         }
         let after_ok = end >= letters.len() || !letters[end].is_alphanumeric();
         let least = if start == '+' { 9 } else { 10 };
         if (least..=15).contains(&digits) && after_ok {
            found += 1;
            index = end;
            continue;
         }
      }
      index += 1;
   }
   found
}

fn valid_iban(raw: &str) -> bool {
   let compact = raw.chars().filter(|letter| !letter.is_whitespace()).collect::<String>().to_ascii_uppercase();
   if !(15..=34).contains(&compact.len()) {
      return false;
   }
   let bytes = compact.as_bytes();
   if !(bytes[0].is_ascii_uppercase() && bytes[1].is_ascii_uppercase() && bytes[2].is_ascii_digit() && bytes[3].is_ascii_digit()) {
      return false;
   }
   if !compact.chars().all(|letter| letter.is_ascii_alphanumeric()) {
      return false;
   }
   let moved = format!("{}{}", &compact[4..], &compact[..4]);
   let mut rest = 0u32;
   for letter in moved.chars() {
      let value = letter.to_digit(36).unwrap_or(0);
      for digit in value.to_string().chars() {
         rest = (rest * 10 + digit.to_digit(10).unwrap_or(0)) % 97;
      }
   }
   rest == 1
}

fn has_iban(text: &str) -> bool {
   let words = text.split_whitespace().collect::<Vec<_>>();
   for start in 0..words.len() {
      let mut joined = String::new();
      for word in words.iter().skip(start).take(9) {
         joined.push_str(word);
         if joined.len() >= 15 && valid_iban(&joined) {
            return true;
         }
         if joined.len() > 34 {
            break;
         }
      }
   }
   false
}

fn without_links(text: &str) -> String {
   text
      .split_whitespace()
      .filter(|word| !word.contains("://") && !word.starts_with("<@") && !word.starts_with("<#"))
      .collect::<Vec<_>>()
      .join(" ")
}

fn check(text: &str, private: &[String]) -> Vec<String> {
   let plain = without_links(text);
   let lower = plain.to_lowercase();
   let mut what = Vec::new();
   if plain.split_whitespace().any(looks_like_email) {
      what.push("an email address".to_owned());
   }
   let iban = has_iban(&plain);
   if !iban && phone_numbers(&plain) > 0 {
      what.push("a phone number".to_owned());
   }
   if iban {
      what.push("a bank account number".to_owned());
   }
   for word in private {
      if lower.contains(&word.to_lowercase()) {
         what.push(format!("\"{word}\""));
      }
   }
   what
}

fn private_words(text: &str) -> Vec<String> {
   text
      .lines()
      .map(str::trim)
      .filter(|word| word.chars().count() >= 3)
      .map(str::to_owned)
      .collect()
}

fn build(findings: &[Finding], checked: usize, scope: &str) -> Option<Node> {
   let root = kit::column(PAGE_ROOT, Space::Md)?;
   let body = kit::scroll()?;
   let column = kit::column(0, Space::Md)?;
   let stats = kit::row(0, Space::Sm)?;
   kit::add(&stats, kit::stat("Messages checked", &checked.to_string(), Some(scope), None));
   kit::add(&stats, kit::stat("Worth a look", &findings.len().to_string(), None, Some(AMBER)));
   column.insert(&stats, None);
   kit::add(
      &column,
      kit::text(
         "Your own older messages that contain personal details. Open one and edit or delete it if it shouldn't stay. Nothing leaves your device.",
         TextStyle::Muted,
      ),
   );
   let card = kit::card(Some("Newest first"), None)?;
   for (index, finding) in findings.iter().enumerate() {
      let row = kit::row(0, Space::Sm)?;
      let words = kit::column(0, Space::Xs)?;
      kit::add(&words, kit::text(&finding.excerpt, TextStyle::Body));
      kit::add(
         &words,
         kit::text(
            &format!("Contains {} · {}", finding.what.join(", "), clock::short(clock::snowflake_ms(finding.message))),
            TextStyle::Muted,
         ),
      );
      row.insert(&words, None);
      let offset = u32::try_from(index).ok()?;
      kit::add(&row, kit::button(JUMP_BASE + offset, "Go to message", ButtonStyle::Ghost));
      card.insert(&row, None);
   }
   column.insert(&card, None);
   body.insert(&column, None);
   root.insert(&body, None);
   Some(root)
}

async fn run(place: Place) {
   let Some(channel) = place.channel else {
      toast("Open a server or chat first");
      return;
   };
   let Some(me) = current_user() else {
      toast("Discord is still starting. Try again in a moment");
      return;
   };
   if BUSY.replace(true) {
      toast("Still checking, one moment");
      return;
   }
   let options = Options::load();
   let private = private_words(&options.private);
   toast("Checking your older messages…");
   let result = history::search(PLUGIN, place.guild, channel, &format!("author_id={me}"), options.depth.pages()).await;
   BUSY.set(false);
   let messages = match result {
      Ok(messages) => messages,
      Err(failure) => {
         toast(failure.sentence());
         return;
      },
   };
   let scope = if place.guild.is_some() { "in this server" } else { "in this chat" };
   if messages.is_empty() {
      toast(&format!("You haven't written anything {scope} yet"));
      return;
   }
   let mut findings = Vec::new();
   for message in &messages {
      let content = message.get("content").and_then(|content| content.text()).unwrap_or_default();
      let what = check(&content, &private);
      if what.is_empty() {
         continue;
      }
      let (Some(id), Some(channel)) = (history::message_id(message), history::id_of(message.get("channel_id"))) else {
         continue;
      };
      findings.push(Finding {
         message: id,
         channel,
         what,
         excerpt: kit::clip(&content, 160),
      });
   }
   if findings.is_empty() {
      toast(&format!("All clear. None of your last {} messages {scope} contain personal details", messages.len()));
      return;
   }
   SHOWN.set(None);
   let Some(root) = build(&findings, messages.len(), scope) else {
      toast("The results could not be opened");
      return;
   };
   match open_page("Personal details in your messages", &root) {
      Ok(mounted) => SHOWN.set(Some(Shown {
         _mounted: mounted,
         _root: root,
         targets: findings.iter().map(|finding| (finding.channel, finding.message)).collect(),
         guild: place.guild,
      })),
      Err(err) => {
         write(Level::Warn, &format!("{PLUGIN}: page: {}", err.name()));
         toast("The results could not be opened");
      },
   }
}

struct OldMessageCheck;

#[velacord_sdk::plugin(
   grants: [discord_read, navigation],
   settings: Options,
   description: "Adds a /checkmymessages command that finds your own older messages in a server or chat that contain an email, phone number, bank account or words you mark as private",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for OldMessageCheck {
   async fn init() -> Result<(), String> {
      let command = register(COMMAND, "checkmymessages", "Find personal details in your older messages here", None)
         .map_err(|err| format!("no /checkmymessages command: {}", err.name()))?;
      SLASH.set(Some(command));
      Ok(())
   }

   async fn command(_tag: u32, _args: String, place: Place) -> Outcome {
      run(place).await;
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => SHOWN.set(None),
         (tag, Event::Press) if tag >= JUMP_BASE => {
            let target = SHOWN.with_borrow(|shown| {
               let shown = shown.as_ref()?;
               let (channel, message) = *shown.targets.get(usize::try_from(tag - JUMP_BASE).ok()?)?;
               Some((shown.guild, channel, message))
            });
            match target {
               Some((guild, channel, message)) => {
                  if open_message(guild, channel, message).is_err() {
                     toast("Couldn't jump to that message");
                  }
               },
               None => toast("That message is no longer listed"),
            }
         },
         _ => {},
      }
   }
}
