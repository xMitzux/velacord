mod clock;
mod history;
use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   app,
   build,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   screen,
   travel,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
   wording,
};

const PLUGIN: &str = "old-message-check";
const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 2;
const JUMP_BASE: u32 = 10_000;
const AMBER: u32 = 0xFFF0_B232;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum Depth {
   #[offer(value = "100", label = "Your last 100 messages")]
   Short,
   #[offer(value = "250", label = "Your last 250 messages")]
   Medium,
   #[offer(value = "500", label = "Your last 500 messages")]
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

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "depth",
      title = "How far back to check",
      about = "Older messages take longer because Discord search is slow",
      usual = Depth::Medium
   )]
   depth:   Depth,
   #[option(
      key = "private",
      title = "Your private words",
      about = "Your real name, street, school or anything else you don't want in old messages. One per line, only checked on this device",
      usual = "",
      lines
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
   _mounted: screen::Shown,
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
      && local
         .chars()
         .all(|letter| letter.is_alphanumeric() || "._%+-".contains(letter))
      && domain.contains('.')
      && !domain.starts_with('.')
      && !domain.ends_with('.')
      && domain
         .rsplit('.')
         .next()
         .is_some_and(|tld| tld.len() >= 2 && tld.chars().all(char::is_alphabetic))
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
         while end < letters.len()
            && (letters[end].is_ascii_digit() || " -()+".contains(letters[end]))
         {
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
   let compact = raw
      .chars()
      .filter(|letter| !letter.is_whitespace())
      .collect::<String>()
      .to_ascii_uppercase();
   if !(15..=34).contains(&compact.len()) {
      return false;
   }
   let bytes = compact.as_bytes();
   if !(bytes[0].is_ascii_uppercase()
      && bytes[1].is_ascii_uppercase()
      && bytes[2].is_ascii_digit()
      && bytes[3].is_ascii_digit())
   {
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
   let root = build::column(PAGE_ROOT, Gap::Medium)?;
   let body = build::scroll()?;
   let column = build::column(0, Gap::Medium)?;
   let stats = build::row(0, Gap::Small)?;
   build::add(
      &stats,
      build::stat("Messages checked", &checked.to_string(), Some(scope), None),
   );
   build::add(
      &stats,
      build::stat(
         "Worth a look",
         &findings.len().to_string(),
         None,
         Some(AMBER),
      ),
   );
   column.put(&stats, None);
   build::add(
      &column,
      build::text(
         "Your own older messages that contain personal details. Open one and edit or delete it if it shouldn't stay. Nothing leaves your device.",
         Lettering::Quiet,
      ),
   );
   let card = build::card(Some("Newest first"), None)?;
   for (index, finding) in findings.iter().enumerate() {
      let row = build::row(0, Gap::Small)?;
      let words = build::column(0, Gap::Tiny)?;
      build::add(&words, build::text(&finding.excerpt, Lettering::Normal));
      build::add(
         &words,
         build::text(
            &format!(
               "Contains {} · {}",
               finding.what.join(", "),
               clock::short(clock::snowflake_ms(finding.message))
            ),
            Lettering::Quiet,
         ),
      );
      row.put(&words, None);
      let offset = u32::try_from(index).ok()?;
      build::add(
         &row,
         build::button(JUMP_BASE + offset, "Go to message", ButtonLook::Bare),
      );
      card.put(&row, None);
   }
   column.put(&card, None);
   body.put(&column, None);
   root.put(&body, None);
   Some(root)
}

async fn run(place: Spot) {
   let Some(channel) = place.channel else {
      screen::toast("Open a server or chat first");
      return;
   };
   let Some(me) = app::me() else {
      screen::toast("Discord is still starting. Try again in a moment");
      return;
   };
   if BUSY.replace(true) {
      screen::toast("Still checking, one moment");
      return;
   }
   let options = Options::load();
   let private = private_words(&options.private);
   screen::toast("Checking your older messages…");
   let result = history::search(
      PLUGIN,
      place.guild,
      channel,
      &format!("author_id={me}"),
      options.depth.pages(),
   )
   .await;
   BUSY.set(false);
   let messages = match result {
      Ok(messages) => messages,
      Err(failure) => {
         screen::toast(failure.sentence());
         return;
      },
   };
   let scope = if place.guild.is_some() {
      "in this server"
   } else {
      "in this chat"
   };
   if messages.is_empty() {
      screen::toast(&format!("You haven't written anything {scope} yet"));
      return;
   }
   let mut findings = Vec::new();
   for message in &messages {
      let content = message.text("content").unwrap_or_default();
      let what = check(&content, &private);
      if what.is_empty() {
         continue;
      }
      let (Some(id), Some(channel)) = (
         history::message_id(message),
         history::id_of(message.at("channel_id")),
      ) else {
         continue;
      };
      findings.push(Finding {
         message: id,
         channel,
         what,
         excerpt: wording::clip(&content, 160),
      });
   }
   if findings.is_empty() {
      screen::toast(&format!(
         "All clear. None of your last {} messages {scope} contain personal details",
         messages.len()
      ));
      return;
   }
   SHOWN.set(None);
   let Some(root) = build(&findings, messages.len(), scope) else {
      screen::toast("The results could not be opened");
      return;
   };
   match screen::open_page("Personal details in your messages", &root) {
      Ok(mounted) => {
         SHOWN.set(Some(Shown {
            _mounted: mounted,
            _root:    root,
            targets:  findings
               .iter()
               .map(|finding| (finding.channel, finding.message))
               .collect(),
            guild:    place.guild,
         }))
      },
      Err(err) => {
         app::warn(&format!("{PLUGIN}: page: {}", err.name()));
         screen::toast("The results could not be opened");
      },
   }
}

struct OldMessageCheck;

#[velacord_sdk::plugin(
   options: Options,
   description: "Adds a /checkmymessages command that finds your own older messages in a server or chat that contain an email, phone number, bank account or words you mark as private",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for OldMessageCheck {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         COMMAND,
         "checkmymessages",
         "Find personal details in your older messages here",
         None,
         &Form::Words,
      )
      .map_err(|err| format!("no /checkmymessages command: {}", err.name()))?;
      SLASH.set(Some(command));
      Ok(())
   }

   async fn run(_tag: u32, Call { spot: place, .. }: Call) -> commands::Answer {
      run(place).await;
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => SHOWN.set(None),
         (tag, Touch::Pressed) if tag >= JUMP_BASE => {
            let target = SHOWN.with_borrow(|shown| {
               let shown = shown.as_ref()?;
               let (channel, message) =
                  *shown.targets.get(usize::try_from(tag - JUMP_BASE).ok()?)?;
               Some((shown.guild, channel, message))
            });
            match target {
               Some((guild, channel, message)) => {
                  if travel::to_message(guild, channel, message).is_err() {
                     screen::toast("Couldn't jump to that message");
                  }
               },
               None => screen::toast("That message is no longer listed"),
            }
         },
         _ => {},
      }
   }
}
