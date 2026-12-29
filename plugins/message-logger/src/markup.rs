const LAST_SECOND: i64 = 8_640_000_000_000;
const DAY: i64 = 86_400;
const FENCE: &str = "```";
const MONTHS: [&str; 12] = [
   "January",
   "February",
   "March",
   "April",
   "May",
   "June",
   "July",
   "August",
   "September",
   "October",
   "November",
   "December",
];
const WEEKDAYS: [&str; 7] = [
   "Thursday",
   "Friday",
   "Saturday",
   "Sunday",
   "Monday",
   "Tuesday",
   "Wednesday",
];
const PAGES: [(&str, &str); 4] = [
   ("customize", "Channels & Roles"),
   ("browse", "Browse Channels"),
   ("guide", "Server Guide"),
   ("linked-roles", "Linked Roles"),
];
const HEADINGS: [&str; 4] = ["# ", "## ", "### ", "-# "];
const QUOTES: [&str; 2] = [">>> ", "> "];
const BULLETS: [&str; 2] = ["- ", "* "];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mention {
   Person(u64),
   Channel(u64),
   Role(u64),
}

pub trait Known {
   fn name(&self, mention: Mention) -> Option<&str>;
}

#[derive(Clone, Copy)]
pub struct Clock {
   pub now:    u64,
   pub offset: fn(u64) -> Option<i32>,
}

pub fn mentions(text: &str) -> Vec<Mention> {
   text
      .match_indices('<')
      .filter_map(|(at, _)| mention(tag(&text[at..])?))
      .collect()
}

pub fn plain(text: &str, names: &impl Known, clock: Clock) -> String {
   let mut reader = Reader {
      text,
      names,
      clock,
      at: 0,
      out: Vec::new(),
      open: Vec::new(),
      link: None,
   };
   reader.read();
   reader
      .out
      .into_iter()
      .fold(String::with_capacity(text.len()), |mut plain, part| {
         match part {
            Part::Text(text) => plain.push_str(&text),
            Part::Marks { mark, count } => plain.extend(std::iter::repeat_n(mark, count)),
         }
         plain
      })
}

fn tag(text: &str) -> Option<&str> {
   let end = text.find(['>', '\n'])?;
   text[..end]
      .strip_prefix('<')
      .filter(|_| text[end..].starts_with('>'))
}

fn number(text: &str) -> Option<u64> {
   text
      .bytes()
      .all(|byte| byte.is_ascii_digit())
      .then(|| text.parse().ok())
      .flatten()
}

fn mention(tag: &str) -> Option<Mention> {
   if let Some(id) = tag.strip_prefix('#') {
      return number(id).map(Mention::Channel);
   }
   let id = tag.strip_prefix('@')?;
   if let Some(id) = id.strip_prefix('&') {
      return number(id).map(Mention::Role);
   }
   number(id.strip_prefix('!').unwrap_or(id)).map(Mention::Person)
}

enum Part {
   Text(String),
   Marks { mark: char, count: usize },
}

struct Opener {
   part:  usize,
   mark:  char,
   tight: bool,
}

struct Reader<'text, N> {
   text:  &'text str,
   names: &'text N,
   clock: Clock,
   at:    usize,
   out:   Vec<Part>,
   open:  Vec<Opener>,
   link:  Option<(usize, usize)>,
}

impl<'text, N: Known> Reader<'text, N> {
   fn read(&mut self) {
      let mut new_line = true;
      while self.at < self.text.len() {
         if new_line {
            self.line_signs();
         }
         new_line = self.step();
      }
   }

   fn rest(&self) -> &'text str {
      &self.text[self.at..]
   }

   fn say(&mut self, text: &str) {
      if let Some(Part::Text(last)) = self.out.last_mut() {
         last.push_str(text);
      } else if !text.is_empty() {
         self.out.push(Part::Text(text.to_owned()));
      }
   }

   fn step(&mut self) -> bool {
      if let Some((end, after)) = self.link
         && end == self.at
      {
         self.at = after;
         self.link = None;
         return false;
      }
      let Some(next) = self.rest().chars().next() else {
         return false;
      };
      let found = match next {
         '\\' => self.escaped(),
         '`' => self.code(),
         '<' => self.angle(),
         '[' => self.named_link(),
         'h' => self.address(),
         '*' | '_' | '~' | '|' => self.marks(next),
         _ => None,
      };
      if let Some(length) = found {
         self.at += length;
         return false;
      }
      self.at += next.len_utf8();
      self.say(next.encode_utf8(&mut [0; 4]));
      next == '\n'
   }

   fn line_signs(&mut self) {
      if let Some(sign) = QUOTES.iter().find(|sign| self.rest().starts_with(**sign)) {
         self.at += sign.len();
      }
      let heading = HEADINGS.iter().find(|sign| {
         self.rest().strip_prefix(**sign).is_some_and(|title| {
            title
               .lines()
               .next()
               .is_some_and(|title| !title.trim().is_empty())
         })
      });
      if let Some(sign) = heading {
         self.at += sign.len();
         return;
      }
      let indent = self.rest().bytes().take_while(|byte| *byte == b' ').count();
      let item = self.at + indent;
      if let Some(sign) = BULLETS
         .iter()
         .find(|sign| self.text[item..].starts_with(**sign))
      {
         self.say(&format!("{:indent$}\u{2022} ", ""));
         self.at = item + sign.len();
      }
   }

   fn escaped(&mut self) -> Option<usize> {
      let sign = self.rest()[1..]
         .chars()
         .next()
         .filter(char::is_ascii_punctuation)?;
      self.say(sign.encode_utf8(&mut [0; 4]));
      Some(1 + sign.len_utf8())
   }

   fn code(&mut self) -> Option<usize> {
      self.code_block().or_else(|| self.code_span())
   }

   fn code_block(&mut self) -> Option<usize> {
      let inside = self.rest().strip_prefix(FENCE)?;
      let end = inside
         .find(FENCE)
         .filter(|end| !inside[..*end].trim().is_empty())?;
      let whole = &inside[..end];
      let code = match whole.split_once('\n') {
         Some((language, code)) if is_language(language) && !code.trim().is_empty() => code,
         _ => whole,
      };
      let mut code = code.trim_matches('\n').to_owned();
      if !self.at_line_start() {
         code.insert(0, '\n');
      }
      let after = &inside[end + FENCE.len()..];
      if !after.is_empty() && !after.starts_with('\n') {
         code.push('\n');
      }
      self.say(&code);
      Some(2 * FENCE.len() + end)
   }

   fn at_line_start(&self) -> bool {
      match self.out.last() {
         None => true,
         Some(Part::Text(text)) => text.ends_with('\n'),
         Some(Part::Marks { .. }) => false,
      }
   }

   fn code_span(&mut self) -> Option<usize> {
      let rest = self.rest();
      let ticks = run(rest, '`');
      let mut from = ticks;
      while let Some(next) = rest[from..].find('`') {
         let start = from + next;
         let length = run(&rest[start..], '`');
         if length == ticks && !rest[ticks..start].trim().is_empty() {
            self.say(&rest[ticks..start]);
            return Some(start + length);
         }
         from = start + length;
      }
      self.say(&"`".repeat(ticks));
      Some(ticks)
   }

   fn angle(&mut self) -> Option<usize> {
      let tag = tag(self.rest())?;
      let shown = shown_tag(tag, self.names, self.clock)?;
      self.say(&shown);
      Some(tag.len() + 2)
   }

   fn named_link(&mut self) -> Option<usize> {
      let rest = self.rest();
      let label = rest[1..].split(['[', ']']).next()?;
      let target = rest[1 + label.len()..].strip_prefix("](")?;
      if label.trim().is_empty() || !is_address(target.trim_start_matches('<')) {
         return None;
      }
      let end = closing_bracket(target)?;
      let label_end = self.at + 1 + label.len();
      self.link = Some((label_end, label_end + 2 + end + 1));
      Some(1)
   }

   fn address(&mut self) -> Option<usize> {
      let rest = self.rest();
      if !is_address(rest) {
         return None;
      }
      let end = rest
         .find(|sign: char| {
            sign.is_whitespace() || matches!(sign, '<' | '>' | '*' | '|' | '~' | '`' | ']' | ')')
         })
         .unwrap_or(rest.len());
      let address = rest[..end].trim_end_matches('_');
      self.say(address);
      Some(address.len())
   }

   fn marks(&mut self, mark: char) -> Option<usize> {
      let count = run(self.rest(), mark);
      let before = self.text[..self.at].chars().next_back();
      let after = self.rest()[count..].chars().next();
      let inside_word = mark == '_'
         && [before, after]
            .iter()
            .all(|side| side.is_some_and(char::is_alphanumeric));
      let touches = |side: Option<char>| side.is_some_and(|side| !side.is_whitespace());
      let left = if before.is_none() {
         count
      } else {
         self.close(mark, count, touches(before) && !inside_word)
      };
      let tight = touches(after) && !inside_word;
      if left > 0 {
         if after.is_some() && (left > 1 || tight) {
            self.open.push(Opener {
               part: self.out.len(),
               mark,
               tight,
            });
         }
         self.out.push(Part::Marks { mark, count: left });
      }
      Some(count)
   }

   fn close(&mut self, mark: char, mut count: usize, tight: bool) -> usize {
      while count > 0 {
         let Some(at) = self.open.iter().rposition(|opener| opener.mark == mark) else {
            break;
         };
         let opener = &self.open[at];
         if let [Part::Text(between)] = &self.out[opener.part + 1..]
            && between.trim().is_empty()
         {
            break;
         }
         let Some(Part::Marks { count: open, .. }) = self.out.get_mut(opener.part) else {
            break;
         };
         let taken = if *open > 1 && count > 1 {
            2
         } else if tight && opener.tight && matches!(mark, '*' | '_') {
            1
         } else {
            break;
         };
         *open -= taken;
         count -= taken;
         let used_up = *open == 0 || (*open == 1 && !opener.tight);
         self.open.truncate(if used_up { at } else { at + 1 });
      }
      count
   }
}

fn run(text: &str, sign: char) -> usize {
   text.chars().take_while(|next| *next == sign).count()
}

fn is_language(line: &str) -> bool {
   line
      .chars()
      .all(|sign| sign.is_ascii_alphanumeric() || matches!(sign, '+' | '-' | '_' | '.' | '#'))
}

fn is_address(text: &str) -> bool {
   ["https://", "http://"]
      .iter()
      .any(|start| text.starts_with(start))
}

fn closing_bracket(target: &str) -> Option<usize> {
   let mut depth = 0usize;
   for (at, sign) in target.char_indices() {
      match sign {
         '\n' => return None,
         '(' => depth += 1,
         ')' if depth == 0 => return Some(at),
         ')' => depth -= 1,
         _ => {},
      }
   }
   None
}

fn shown_tag(tag: &str, names: &impl Known, clock: Clock) -> Option<String> {
   if is_address(tag) {
      return Some(tag.to_owned());
   }
   if let Some(mention) = mention(tag) {
      return Some(shown_mention(mention, names));
   }
   if let Some(time) = tag.strip_prefix("t:") {
      return shown_time(time, clock);
   }
   if let Some(page) = tag.strip_prefix("id:") {
      return PAGES
         .iter()
         .find_map(|(id, name)| (*id == page).then(|| (*name).to_owned()));
   }
   let (name, id) = tag.rsplit_once(':')?;
   number(id).filter(|_| !id.is_empty())?;
   if name.len() > 1 && name.starts_with('/') {
      return Some(name.to_owned());
   }
   let emoji = name.strip_prefix(':').or_else(|| name.strip_prefix("a:"))?;
   (!emoji.is_empty() && !emoji.contains(':')).then(|| format!(":{emoji}:"))
}

fn shown_mention(mention: Mention, names: &impl Known) -> String {
   let name = names.name(mention);
   match mention {
      Mention::Person(_) => format!("@{}", name.unwrap_or("unknown-user")),
      Mention::Channel(_) => format!("#{}", name.unwrap_or("unknown")),
      Mention::Role(_) => {
         let name = name.unwrap_or("deleted-role");
         format!("@{}", name.strip_prefix('@').unwrap_or(name))
      },
   }
}

fn shown_time(time: &str, clock: Clock) -> Option<String> {
   let (seconds, style) = time.split_once(':').unwrap_or((time, "f"));
   let seconds = seconds
      .parse::<i64>()
      .ok()
      .filter(|seconds| seconds.abs() <= LAST_SECOND)?;
   if style == "R" {
      let now = i64::try_from(clock.now / 1000).unwrap_or(i64::MAX);
      return Some(relative(seconds.saturating_sub(now)));
   }
   let offset = u64::try_from(seconds)
      .ok()
      .and_then(|seconds| (clock.offset)(seconds * 1000));
   let zone = if offset.is_some() { "" } else { " UTC" };
   let local = seconds + offset.map_or(0, i64::from);
   let (days, second) = (local.div_euclid(DAY), local.rem_euclid(DAY));
   let (year, month, day) = date(days);
   let clock = format!("{:02}:{:02}", second / 3600, second / 60 % 60);
   let long = format!("{} {day}, {year}", MONTHS[month - 1]);
   Some(match style {
      "t" => format!("{clock}{zone}"),
      "T" => format!("{clock}:{:02}{zone}", second % 60),
      "d" => format!("{month:02}/{day:02}/{year}"),
      "D" => long,
      "f" => format!("{long} {clock}{zone}"),
      "F" => {
         let weekday = usize::try_from(days.rem_euclid(7)).map_or("", |day| WEEKDAYS[day]);
         format!("{weekday}, {long} {clock}{zone}")
      },
      _ => return None,
   })
}

fn date(days: i64) -> (i64, usize, i64) {
   let mut year = 1970 + days.div_euclid(146_097) * 400;
   let mut left = days.rem_euclid(146_097);
   loop {
      let length = if is_leap(year) { 366 } else { 365 };
      if left < length {
         break;
      }
      left -= length;
      year += 1;
   }
   let february = if is_leap(year) { 29 } else { 28 };
   let mut month = 1;
   for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30] {
      if left < length {
         break;
      }
      left -= length;
      month += 1;
   }
   (year, month, left + 1)
}

const fn is_leap(year: i64) -> bool {
   year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn relative(seconds: i64) -> String {
   let away = seconds.unsigned_abs();
   let (size, unit) = [
      (31_536_000, "year"),
      (2_592_000, "month"),
      (86_400, "day"),
      (3_600, "hour"),
      (60, "minute"),
   ]
   .into_iter()
   .find(|(size, _)| away >= *size)
   .unwrap_or((1, "second"));
   let count = away / size;
   let ending = if count == 1 { "" } else { "s" };
   if seconds < 0 {
      format!("{count} {unit}{ending} ago")
   } else {
      format!("in {count} {unit}{ending}")
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   struct People;

   impl Known for People {
      fn name(&self, mention: Mention) -> Option<&str> {
         match mention {
            Mention::Person(1) => Some("Ada"),
            Mention::Channel(2) => Some("general"),
            Mention::Role(3) => Some("Mods"),
            Mention::Role(4) => Some("@everyone"),
            _ => None,
         }
      }
   }

   fn shown(text: &str) -> String {
      plain(text, &People, Clock {
         now:    1_765_000_000_000,
         offset: |_| None,
      })
   }

   fn check(cases: &[(&str, &str)]) {
      for (text, wanted) in cases {
         assert_eq!(shown(text), *wanted, "{text}");
      }
   }

   #[test]
   fn names_take_the_place_of_mentions() {
      check(&[
         ("hi <@1> and <@!1>", "hi @Ada and @Ada"),
         ("<#2> <@&3> <@&4>", "#general @Mods @everyone"),
         ("<@9> <#9> <@&9>", "@unknown-user #unknown @deleted-role"),
         ("<:blob:123> <a:party:456>", ":blob: :party:"),
         ("</ban user:789>", "/ban user"),
         (
            "<id:customize> <id:linked-roles> <id:else>",
            "Channels & Roles Linked Roles <id:else>",
         ),
         ("<https://example.com/a>", "https://example.com/a"),
         ("a < b > c", "a < b > c"),
      ]);
      assert_eq!(mentions("<@1> `<#2>` <@&3> <:a:4> <@x>"), [
         Mention::Person(1),
         Mention::Channel(2),
         Mention::Role(3)
      ]);
   }

   #[test]
   fn times_read_like_in_the_chat() {
      check(&[
         ("<t:0:F>", "Thursday, January 1, 1970 00:00 UTC"),
         ("<t:1765000000>", "December 6, 2025 05:46 UTC"),
         ("<t:1765000000:f>", "December 6, 2025 05:46 UTC"),
         ("<t:1765000000:t>", "05:46 UTC"),
         ("<t:1765000000:T>", "05:46:40 UTC"),
         ("<t:1765000000:d>", "12/06/2025"),
         ("<t:1765000000:D>", "December 6, 2025"),
         ("<t:1709164800:F>", "Thursday, February 29, 2024 00:00 UTC"),
         ("<t:-1:F>", "Wednesday, December 31, 1969 23:59 UTC"),
         ("<t:1764996400:R>", "1 hour ago"),
         ("<t:1765172800:R>", "in 2 days"),
         ("<t:1765000000:R>", "in 0 seconds"),
         ("<t:1765000001:R>", "in 1 second"),
      ]);
      let local = plain("<t:1765000000:F>", &People, Clock {
         now:    0,
         offset: |_| Some(3600),
      });
      assert_eq!(local, "Saturday, December 6, 2025 06:46");
   }

   #[test]
   fn marks_go_away_only_in_pairs() {
      check(&[
         ("**bold** *it* _it_ __u__ ~~s~~ ||sp||", "bold it it u s sp"),
         ("***both***", "both"),
         (
            "snake_case_name 2*3*4 a * b * c",
            "snake_case_name 234 a * b * c",
         ),
         ("**unclosed", "**unclosed"),
         ("**a*", "*a"),
         ("~one~ |two| ~~~", "~one~ |two| ~~~"),
         ("**** __ __", "**** __ __"),
         ("** wide ** || open ||", " wide   open "),
         ("**two\nlines**", "two\nlines"),
         ("(_a_) _b_c_", "(a) b_c"),
         ("https://example.com/_a_/_b_", "https://example.com/_a_/_b_"),
      ]);
   }

   #[test]
   fn code_stays_as_it_was_written() {
      check(&[
         ("`<@1> **x**` \\*no\\*", "<@1> **x** *no*"),
         ("``a ` b`` `open", "a ` b `open"),
         ("```rust\nlet a = *b*;\n```", "let a = *b*;"),
         ("see ```one``` two", "see \none\n two"),
         ("a\n```\nx\n  y\n```\nb", "a\nx\n  y\nb"),
         ("```\n\n```", "```\n\n```"),
      ]);
   }

   #[test]
   fn links_and_line_signs_leave_only_the_words() {
      check(&[
         ("[site](https://example.com) [x](y)", "site [x](y)"),
         ("[**a**](https://example.com/b_(c)) d", "a d"),
         ("[a [b](<https://example.com>)", "[a b"),
         (
            "# Title\n## Two\n### Three\n-# small\n#not",
            "Title\nTwo\nThree\nsmall\n#not",
         ),
         ("> quote\n>>> # big", "quote\nbig"),
         (
            "- item\n  * item\n-no",
            "\u{2022} item\n  \u{2022} item\n-no",
         ),
         ("a # b > c - d", "a # b > c - d"),
         ("# ", "# "),
      ]);
   }

   #[test]
   fn nothing_strange_breaks_it() {
      for text in [
         "",
         "<",
         "<@",
         "<@>",
         "<t:>",
         "<t:1:x>",
         "<:a:>",
         "<::1>",
         "</:1>",
         "[a](",
         "[",
         "[](https://a)",
         "`",
         "``",
         "```",
         "\\",
         "\\\u{e9}",
         "<t:-99999999999999:F>",
         "<t:99999999999999:R>",
         "<@99999999999999999999999>",
      ] {
         assert_eq!(shown(text), text);
      }
      assert_eq!(shown("**\u{e9}** *\u{1f600}*"), "\u{e9} \u{1f600}");
      assert_eq!(shown("<t:8640000000000:D>"), "September 13, 275760");
      assert_eq!(shown("<t:-8640000000000:D>"), "April 20, -271821");
   }

   #[test]
   fn thousands_of_open_marks_stay_fast() {
      let started = std::time::Instant::now();
      for piece in [
         "*a ", "_a ", "**a *b ", "~~a ||b ", "`a ``b ", "[a", "<a", "a* ",
      ] {
         let text = piece.repeat(4000);
         let letters = |text: &str| text.matches('a').count();
         assert_eq!(letters(&shown(&text)), letters(&text), "{piece}");
      }
      assert!(started.elapsed().as_secs() < 5);
   }
}
