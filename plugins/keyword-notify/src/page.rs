use std::collections::{
   HashMap,
   HashSet,
};

use velacord_sdk::{
   clock::Moment,
   options,
   options::{
      Control,
      OptionRow,
      Value,
   },
};

use crate::{
   history::Match,
   keywords::Keywords,
};

pub const KEYWORDS: &str = "keywords";
pub const CATCH_UP: &str = "catchUp";
pub const HISTORY: &str = "history";
const WHOLE_WORDS: &str = "wholeWords";
const SCOPE: &str = "scope";
const PICKED: &str = "picked";
const EVERYWHERE: &str = "all";
const NEVER: &str = "0";
const SERVER: &str = "server-";
const MATCH: &str = "match-";

pub struct Choices {
   pub keywords:       Keywords,
   pub whole_words:    bool,
   pub catch_up_after: Option<u64>,
   everywhere:         bool,
   picked:             HashSet<u64>,
}

fn its_text(key: &str) -> String {
   match options::read(key) {
      Value::Text(text) => text,
      _ => String::new(),
   }
}

fn is_on(key: &str) -> bool {
   matches!(options::read(key), Value::Switch(true))
}

impl Choices {
   pub fn read(servers: &HashMap<u64, String>) -> Self {
      Self {
         keywords:       Keywords::read(&its_text(KEYWORDS)),
         whole_words:    is_on(WHOLE_WORDS),
         catch_up_after: its_text(CATCH_UP)
            .parse()
            .ok()
            .filter(|minutes| *minutes > 0),
         everywhere:     its_text(SCOPE) == EVERYWHERE,
         picked:         servers
            .keys()
            .copied()
            .filter(|server| is_on(&format!("{SERVER}{server}")))
            .collect(),
      }
   }

   pub fn watches(&self, server: u64) -> bool {
      self.everywhere || self.picked.contains(&server)
   }
}

pub fn match_in(key: &str) -> Option<usize> {
   key.strip_prefix(MATCH)?.parse().ok()
}

fn keyword_help(broken: &[String]) -> String {
   let help = "One word or phrase per line, big and small letters don't matter. A line between slashes, like /cats?/i, is a regex. Lines that start with # are skipped";
   if broken.is_empty() {
      help.to_owned()
   } else {
      format!("{help}. These lines don't work: {}", broken.join(", "))
   }
}

fn first_rows(broken: &[String]) -> Vec<OptionRow> {
   vec![
      OptionRow::of(
         [KEYWORDS, "Keywords", &keyword_help(broken)],
         Control::Lines(String::new()),
      ),
      OptionRow::of(
         [
            WHOLE_WORDS,
            "Only if it's the whole word",
            "cat is then not found in category. Regexes are used exactly as you wrote them",
         ],
         options::switch(true),
      ),
      OptionRow::of(
         [
            CATCH_UP,
            "Look through what you missed",
            "Searches the watched servers by itself with your account for what came in since the last check. Discord doesn't allow automated use of an account and can punish it",
         ],
         options::one_of(NEVER, &[
            [NEVER, "No, only what comes in live"],
            ["20", "Every 20 minutes"],
            ["60", "Every hour"],
         ]),
      ),
      OptionRow::of(
         [
            SCOPE,
            "Servers",
            "Where your keywords are looked for. Direct messages never count",
         ],
         options::one_of(PICKED, &[[PICKED, "Just the servers you pick here"], [
            EVERYWHERE,
            "Every server",
         ]]),
      ),
   ]
}

fn server_rows(servers: &HashMap<u64, String>) -> Vec<OptionRow> {
   let mut sorted = servers
      .iter()
      .map(|(id, name)| (name.to_lowercase(), *id, name))
      .collect::<Vec<_>>();
   sorted.sort_unstable();
   sorted
      .into_iter()
      .map(|(_, id, name)| {
         OptionRow::of([&format!("{SERVER}{id}"), name, ""], options::switch(false))
      })
      .collect()
}

fn written(at: u64) -> String {
   let moment = Moment::utc(at);
   format!("{} {} UTC", moment.date().iso(), moment.time())
}

fn match_rows(matches: &[Match]) -> Vec<OptionRow> {
   let (title, help) = if matches.is_empty() {
      (
         "Matches".to_owned(),
         "Nothing found yet. The latest matches show up here",
      )
   } else {
      (
         format!("Matches ({})", matches.len()),
         "What was found last comes first. A click opens the message, a press here empties the list",
      )
   };
   let mut rows = vec![OptionRow::of(
      [HISTORY, &title, help],
      Control::Button(None),
   )];
   rows.extend(matches.iter().enumerate().map(|(index, found)| {
      OptionRow::of(
         [
            &format!("{MATCH}{index}"),
            &format!("\u{201c}{}\u{201d} in {}", found.text, found.place),
            &format!(
               "{}: {} ({})",
               found.author,
               found.snippet,
               written(found.at)
            ),
         ],
         Control::Button(None),
      )
   }));
   rows
}

pub fn show(servers: &HashMap<u64, String>, matches: &[Match]) {
   if matches!(options::read(KEYWORDS), Value::Nothing) {
      options::show(&first_rows(&[]));
   }
   let broken = Keywords::read(&its_text(KEYWORDS)).broken;
   let mut rows = first_rows(&broken);
   if its_text(SCOPE) != EVERYWHERE {
      rows.extend(server_rows(servers));
   }
   rows.extend(match_rows(matches));
   options::show(&rows);
}
