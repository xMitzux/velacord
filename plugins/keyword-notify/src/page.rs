use std::collections::{
   HashMap,
   HashSet,
};

use velacord_sdk::options::{
   self,
   Choice,
   Control,
   Offer,
   OptionRow,
   Switch,
   Value,
};

use crate::{
   clock::in_utc,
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

fn text_of(key: &str) -> String {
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
         keywords:       Keywords::read(&text_of(KEYWORDS)),
         whole_words:    is_on(WHOLE_WORDS),
         catch_up_after: text_of(CATCH_UP)
            .parse()
            .ok()
            .filter(|minutes| *minutes > 0),
         everywhere:     text_of(SCOPE) == EVERYWHERE,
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

fn spec(key: &str, title: &str, description: Option<&str>, kind: Control) -> OptionRow {
   OptionRow {
      key:     key.to_owned(),
      title:   title.to_owned(),
      about:   description.map(str::to_owned),
      control: kind,
   }
}

fn select(options: &[(&str, &str)], default: &str) -> Control {
   Control::Choice(Choice {
      offers: options
         .iter()
         .map(|&(value, label)| {
            Offer {
               value: value.to_owned(),
               label: label.to_owned(),
            }
         })
         .collect(),
      usual:  default.to_owned(),
   })
}

const fn switch(default: bool) -> Control {
   Control::Switch(Switch {
      on:    default,
      holds: None,
   })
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
      spec(
         KEYWORDS,
         "Keywords",
         Some(&keyword_help(broken)),
         Control::Lines(String::new()),
      ),
      spec(
         WHOLE_WORDS,
         "Whole words only",
         Some("cat is then not found in category. Regexes are used exactly as you wrote them"),
         switch(true),
      ),
      spec(
         CATCH_UP,
         "Catch up on missed messages",
         Some(
            "Searches the watched servers by itself with your account for what came in since the last check. Discord doesn't allow automated use of an account and can punish it",
         ),
         select(
            &[
               (NEVER, "Never, live messages only"),
               ("20", "Every 20 minutes"),
               ("60", "Every hour"),
            ],
            NEVER,
         ),
      ),
      spec(
         SCOPE,
         "Servers",
         Some("Where your keywords are looked for. Direct messages never count"),
         select(
            &[
               (PICKED, "Only the servers picked below"),
               (EVERYWHERE, "Every server"),
            ],
            PICKED,
         ),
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
      .map(|(_, id, name)| spec(&format!("{SERVER}{id}"), name, None, switch(false)))
      .collect()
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
         "The latest matches, newest first. Click one to open the message, or press here to clear them all",
      )
   };
   let mut rows = vec![spec(HISTORY, &title, Some(help), Control::Button(None))];
   rows.extend(matches.iter().enumerate().map(|(index, found)| {
      spec(
         &format!("{MATCH}{index}"),
         &format!("\u{201c}{}\u{201d} in {}", found.text, found.place),
         Some(&format!(
            "{}: {} ({})",
            found.author,
            found.snippet,
            in_utc(found.at)
         )),
         Control::Button(None),
      )
   }));
   rows
}

pub fn show(servers: &HashMap<u64, String>, matches: &[Match]) {
   if matches!(options::read(KEYWORDS), Value::Nothing) {
      options::show(&first_rows(&[]));
   }
   let broken = Keywords::read(&text_of(KEYWORDS)).broken;
   let mut rows = first_rows(&broken);
   if text_of(SCOPE) != EVERYWHERE {
      rows.extend(server_rows(servers));
   }
   rows.extend(match_rows(matches));
   options::show(&rows);
}
