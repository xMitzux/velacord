#[path = "../../secret-leak-guard/src/account.rs"]
mod account;
#[path = "../../secret-leak-guard/src/label.rs"] mod label;

use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   Verdict,
   app,
   screen,
   typing::{
      self,
      Moment,
   },
};

const CONFIRM_MS: u64 = 60_000;
const RESTORE_DELAY_MS: u32 = 300;
const RESTORE: u32 = 1;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "email",
      title = "Email addresses",
      about = "Hold back messages that contain an email address, or lines like email: …",
      usual = true
   )]
   email:  bool,
   #[option(
      key = "paypal",
      title = "PayPal",
      about = "Hold back PayPal links and lines like PayPal: … or PP: …",
      usual = true
   )]
   paypal: bool,
   #[option(
      key = "phone",
      title = "Phone numbers",
      about = "Hold back messages that contain a phone number",
      usual = true
   )]
   phone:  bool,
   #[option(
      key = "bank",
      title = "Bank account numbers (IBAN)",
      about = "Hold back messages that contain a valid IBAN",
      usual = true
   )]
   bank:   bool,
   #[option(
      key = "card",
      title = "Card numbers",
      about = "Hold back messages that contain a valid credit or debit card number",
      usual = true
   )]
   card:   bool,
   #[option(
      key = "ip",
      title = "IP addresses",
      about = "Hold back messages that contain a public IP address. Off by default because version numbers can look like one",
      usual = false
   )]
   ip:     bool,
   #[option(
      key = "words",
      title = "My private words",
      about = "Your own words to watch for, one per line, like your real name, street or school",
      usual = "",
      lines
   )]
   words:  String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Found {
   Email,
   PayPal,
   Phone,
   Bank,
   Card,
   Ip,
   Word,
}

impl Found {
   const fn words(self) -> &'static str {
      match self {
         Self::Email => "an email address",
         Self::PayPal => "a PayPal account",
         Self::Phone => "a phone number",
         Self::Bank => "a bank account number",
         Self::Card => "a card number",
         Self::Ip => "an IP address",
         Self::Word => "one of your private words",
      }
   }
}

struct Cached {
   email:  bool,
   paypal: bool,
   phone:  bool,
   bank:   bool,
   card:   bool,
   ip:     bool,
   words:  Vec<String>,
}

impl From<Options> for Cached {
   fn from(options: Options) -> Self {
      Self {
         email:  options.email,
         paypal: options.paypal,
         phone:  options.phone,
         bank:   options.bank,
         card:   options.card,
         ip:     options.ip,
         words:  options
            .words
            .lines()
            .map(|line| line.trim().to_lowercase())
            .filter(|line| line.chars().count() >= 3)
            .collect(),
      }
   }
}

struct Held {
   text:    String,
   channel: Option<u64>,
   at:      u64,
}

thread_local! {
   static OPTIONS: RefCell<Option<Cached>> = const { RefCell::new(None) };
   static HOOK: RefCell<Option<typing::Watch>> = const { RefCell::new(None) };
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
   static RESTORING: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn without_links(text: &str) -> String {
   let mut out = String::with_capacity(text.len());
   let mut depth = 0u32;
   for word in text.split_inclusive(char::is_whitespace) {
      let bare = word
         .trim_start_matches(['<', '(', '['])
         .to_ascii_lowercase();
      if bare.starts_with("http://") || bare.starts_with("https://") || bare.starts_with("www.") {
         out.push(' ');
         continue;
      }
      for letter in word.chars() {
         match letter {
            '<' => {
               depth += 1;
               out.push(' ');
            },
            '>' if depth > 0 => {
               depth -= 1;
               out.push(' ');
            },
            _ if depth > 0 => out.push(' '),
            _ => out.push(letter),
         }
      }
   }
   out
}

fn number_runs(text: &str, separators: &str) -> Vec<String> {
   let letters = text.chars().collect::<Vec<_>>();
   let mut runs = Vec::new();
   let mut index = 0;
   while index < letters.len() {
      let letter = letters[index];
      let starts = letter.is_ascii_digit()
         || (letter == '+' && letters.get(index + 1).is_some_and(char::is_ascii_digit));
      let before = index.checked_sub(1).map(|at| letters[at]);
      let clean_start =
         before.is_none_or(|before| !before.is_alphanumeric() && !".:/_#".contains(before));
      if !starts || !clean_start {
         index += 1;
         continue;
      }
      let mut run = String::from(letter);
      let mut end = index + 1;
      while end < letters.len() {
         let next = letters[end];
         if next.is_ascii_digit() {
            run.push(next);
            end += 1;
         } else if separators.contains(next)
            && letters
               .get(end + 1)
               .is_some_and(|after| after.is_ascii_digit() || (next == ' ' && *after == '('))
            && !run.ends_with(|last: char| separators.contains(last))
         {
            run.push(next);
            end += 1;
         } else if next == '(' || next == ')' {
            run.push(next);
            end += 1;
         } else {
            break;
         }
      }
      let after_ok = letters
         .get(end)
         .is_none_or(|after| !after.is_alphanumeric());
      if after_ok {
         runs.push(run);
      }
      index = end.max(index + 1);
   }
   runs
}

fn digits(run: &str) -> String {
   run.chars().filter(char::is_ascii_digit).collect()
}

fn is_phone(run: &str) -> bool {
   let numbers = digits(run);
   let count = numbers.len();
   if run.contains('.') {
      return false;
   }
   if run.starts_with('+') {
      return (9..=15).contains(&count) && !numbers.starts_with('0');
   }
   if numbers.starts_with("00") {
      return (11..=17).contains(&count)
         && numbers
            .as_bytes()
            .get(2)
            .is_some_and(|digit| *digit != b'0');
   }
   numbers.starts_with('0')
      && numbers
         .as_bytes()
         .get(1)
         .is_some_and(|digit| *digit != b'0')
      && (10..=12).contains(&count)
}

fn luhn(numbers: &str) -> bool {
   let mut sum = 0u32;
   for (place, digit) in numbers.bytes().rev().enumerate() {
      let mut value = u32::from(digit - b'0');
      if place % 2 == 1 {
         value *= 2;
         if value > 9 {
            value -= 9;
         }
      }
      sum += value;
   }
   sum % 10 == 0
}

fn is_card(run: &str) -> bool {
   if run.contains(['+', '(', ')', '.', '/']) {
      return false;
   }
   let numbers = digits(run);
   matches!(numbers.len(), 15 | 16)
      && numbers.starts_with(['3', '4', '5', '6'])
      && numbers.bytes().any(|digit| digit != numbers.as_bytes()[0])
      && luhn(&numbers)
}

fn iban_valid(candidate: &str) -> bool {
   if !(15..=34).contains(&candidate.len()) {
      return false;
   }
   let bytes = candidate.as_bytes();
   if !bytes[0].is_ascii_uppercase() || !bytes[1].is_ascii_uppercase() {
      return false;
   }
   if !bytes[2].is_ascii_digit() || !bytes[3].is_ascii_digit() {
      return false;
   }
   if !candidate[4..].bytes().any(|byte| byte.is_ascii_digit()) {
      return false;
   }
   let moved = format!("{}{}", &candidate[4..], &candidate[..4]);
   let mut rest = 0u32;
   for letter in moved.chars() {
      let value = match letter {
         '0'..='9' => letter as u32 - '0' as u32,
         'A'..='Z' => letter as u32 - 'A' as u32 + 10,
         _ => return false,
      };
      rest = if value >= 10 {
         (rest * 100 + value) % 97
      } else {
         (rest * 10 + value) % 97
      };
   }
   rest == 1
}

fn has_iban(text: &str) -> bool {
   let upper = text.to_ascii_uppercase();
   let words = upper
      .split(|letter: char| letter.is_whitespace())
      .map(|word| word.trim_matches(|letter: char| !letter.is_ascii_alphanumeric()))
      .collect::<Vec<_>>();
   for start in 0..words.len() {
      let first = words[start];
      if first.len() < 4 {
         continue;
      }
      let mut joined = String::new();
      for word in &words[start..] {
         if word.is_empty() || !word.chars().all(|letter| letter.is_ascii_alphanumeric()) {
            break;
         }
         joined.push_str(word);
         if joined.len() > 34 {
            break;
         }
         if iban_valid(&joined) {
            return true;
         }
      }
   }
   false
}

fn is_public_ip(token: &str) -> bool {
   let token = token.trim_matches(|letter: char| !letter.is_ascii_digit());
   let parts = token.split('.').collect::<Vec<_>>();
   if parts.len() != 4 {
      return false;
   }
   let mut octets = [0u16; 4];
   for (slot, part) in octets.iter_mut().zip(&parts) {
      if part.is_empty() || part.len() > 3 || !part.chars().all(|letter| letter.is_ascii_digit()) {
         return false;
      }
      if part.len() > 1 && part.starts_with('0') {
         return false;
      }
      let Ok(value) = part.parse::<u16>() else {
         return false;
      };
      if value > 255 {
         return false;
      }
      *slot = value;
   }
   let [first, second, _, _] = octets;
   !(first == 0
      || first == 10
      || first == 127
      || first >= 224
      || (first == 169 && second == 254)
      || (first == 172 && (16..=31).contains(&second))
      || (first == 192 && second == 168)
      || (first == 100 && (64..=127).contains(&second)))
}

fn scan(text: &str, options: &Cached) -> Vec<Found> {
   let mut found = Vec::new();
   let clean = without_links(text);
   let mut add = |kind: Found| {
      if !found.contains(&kind) {
         found.push(kind);
      }
   };
   if options.email && account::email_in(&clean) {
      add(Found::Email);
   }
   if options.paypal && account::paypal_in(text) {
      add(Found::PayPal);
   }
   if options.card && number_runs(&clean, " -").iter().any(|run| is_card(run)) {
      add(Found::Card);
   }
   if options.phone
      && number_runs(&clean, " -/")
         .iter()
         .any(|run| is_phone(run) && !is_card(run))
   {
      add(Found::Phone);
   }
   if options.bank && has_iban(&clean) {
      add(Found::Bank);
   }
   if options.ip
      && clean
         .split(|letter: char| letter.is_whitespace() || letter == ',' || letter == ';')
         .filter(|token| !token.to_ascii_lowercase().starts_with('v'))
         .any(is_public_ip)
   {
      add(Found::Ip);
   }
   if !options.words.is_empty() {
      let lower = text.to_lowercase();
      if options
         .words
         .iter()
         .any(|word| lower.contains(word.as_str()))
      {
         add(Found::Word);
      }
   }
   found
}

fn listing(found: &[Found]) -> String {
   let words = found.iter().map(|kind| kind.words()).collect::<Vec<_>>();
   match words.as_slice() {
      [] => String::new(),
      [one] => (*one).to_owned(),
      [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
   }
}

fn confirmed(text: &str, channel: Option<u64>) -> bool {
   HELD.with_borrow(|held| {
      held.as_ref().is_some_and(|held| {
         held.text == text
            && held.channel == channel
            && app::clock().saturating_sub(held.at) < CONFIRM_MS
      })
   })
}

fn hold(text: &str, channel: Option<u64>) {
   HELD.set(Some(Held {
      text: text.to_owned(),
      channel,
      at: app::clock(),
   }));
}

fn reload() {
   OPTIONS.set(Some(Options::load().into()));
}

struct PersonalInfoGuard;

#[velacord_sdk::plugin(
   options: Options,
   description: "Holds back a message for a second look when it contains an email address, PayPal account, phone number, bank or card number, or words you mark as private",
   version: "1.1.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for PersonalInfoGuard {
   async fn start() -> Result<(), String> {
      reload();
      HOOK.set(Some(typing::follow(0u32, Moment::Send)?));
      Ok(())
   }

   fn before_send(_tag: u32, text: String, place: Spot) -> Verdict {
      if confirmed(&text, place.channel) {
         return Verdict::Keep;
      }
      let found = OPTIONS.with_borrow(|options| {
         options
            .as_ref()
            .map(|options| scan(&text, options))
            .unwrap_or_default()
      });
      if found.is_empty() {
         return Verdict::Keep;
      }
      hold(&text, place.channel);
      RESTORING.set(Some(text));
      app::later(RESTORE, 0);
      screen::toast(&format!(
         "Not sent yet: this looks like {}. Press Enter again to send it anyway",
         listing(&found)
      ));
      Verdict::Drop
   }

   async fn later(tag: u32, _id: u64) {
      if tag != RESTORE {
         return;
      }
      app::sleep(RESTORE_DELAY_MS).await;
      let Some(text) = RESTORING.take() else {
         return;
      };
      if let Err(err) = screen::write(&text) {
         app::warn(&format!(
            "personal-info-guard: putting the text back: {}",
            err.name()
         ));
         screen::toast("Your message was held back. Type it again to send it anyway");
      }
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      reload();
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn all() -> Cached {
      Cached {
         email:  true,
         paypal: true,
         phone:  true,
         bank:   true,
         card:   true,
         ip:     true,
         words:  vec!["musterstraße".to_owned()],
      }
   }

   #[test]
   fn finds_private_things() {
      let options = all();
      assert_eq!(
         scan("write me at max.mustermann@gmail.com", &options),
         vec![Found::Email]
      );
      assert_eq!(scan("call 0151 23456789 tonight", &options), vec![
         Found::Phone
      ]);
      assert_eq!(scan("my number +49 151 2345 6789", &options), vec![
         Found::Phone
      ]);
      assert_eq!(scan("DE89 3704 0044 0532 0130 00", &options), vec![
         Found::Bank
      ]);
      assert_eq!(scan("card 4111 1111 1111 1111", &options), vec![
         Found::Card
      ]);
      assert_eq!(scan("server at 85.214.132.117", &options), vec![Found::Ip]);
      assert_eq!(scan("I live in the Musterstraße 4", &options), vec![
         Found::Word
      ]);
   }

   #[test]
   fn ignores_everyday_text() {
      let options = all();
      for text in [
         "see https://example.com/0151234567890 for details",
         "<@123456789012345678> look at this",
         "meeting at 08:00 on 01.02.2024",
         "version v1.20.3.4 is out",
         "the score was 3-1 and 12-10",
         "1234567890123456789",
         "my id is 1094857261938475021",
         "192.168.1.20 is my router",
         "order 0000000000",
      ] {
         assert!(scan(text, &options).is_empty(), "{text}");
      }
   }
}
