use std::{
   collections::HashMap,
   sync::{
      LazyLock,
      Mutex,
      mpsc::Sender,
   },
};

use phoenix_runtime::wasm::commands::Suggestion;

use crate::{
   commands,
   soon::worker,
   switches::locked,
};

pub const MOST: usize = 25;
const MOST_REMEMBERED: usize = 4096;

type Field = (String, String);

#[derive(Default)]
struct Asked {
   typed:  String,
   values: Vec<Suggestion>,
}

#[derive(Default)]
struct Memory {
   asked:  HashMap<Field, Asked>,
   listed: HashMap<(Field, String), String>,
}

impl Memory {
   fn typed(&mut self, option: &Field, typed: &str) -> bool {
      let picked = self.meant(option, typed).map(str::to_owned);
      let known = self.asked.contains_key(option);
      let asked = self.asked.entry(option.clone()).or_default();
      if let Some(value) = picked {
         let label = typed.to_owned();
         asked.values.retain(|other| other.label != label);
         asked.values.insert(0, Suggestion { label, value });
         asked.values.truncate(MOST);
         return false;
      }
      if known && asked.typed == typed {
         return false;
      }
      typed.clone_into(&mut asked.typed);
      true
   }

   fn waits_for(&mut self, option: &Field, typed: &str) -> Option<&mut Asked> {
      self
         .asked
         .get_mut(option)
         .filter(|asked| asked.typed == typed)
   }

   fn list(&mut self, option: &Field) -> Vec<Suggestion> {
      let Some(asked) = self.asked.get(option) else {
         return Vec::new();
      };
      if self.listed.len() > MOST_REMEMBERED {
         self.listed.clear();
      }
      for value in &asked.values {
         let key = (option.clone(), value.label.clone());
         self.listed.insert(key, value.value.clone());
      }
      asked.values.clone()
   }

   fn meant(&self, option: &Field, label: &str) -> Option<&str> {
      let key = (option.clone(), label.to_owned());
      self.listed.get(&key).map(String::as_str)
   }
}

static MEMORY: LazyLock<Mutex<Memory>> = LazyLock::new(Mutex::default);

fn option(command: &str, parameter: &str) -> Field {
   (command.to_owned(), parameter.to_owned())
}

pub fn list(command: &str, parameter: &str) -> Vec<Suggestion> {
   locked(&MEMORY).list(&option(command, parameter))
}

pub fn meant(command: &str, parameter: &str, label: &str) -> Option<String> {
   let memory = locked(&MEMORY);
   memory
      .meant(&option(command, parameter), label)
      .map(str::to_owned)
}

struct Question {
   option:  Field,
   typed:   String,
   channel: Option<u64>,
}

pub fn typed(command: &str, parameter: &str, typed: &str) {
   static ASK: LazyLock<Option<Sender<Question>>> =
      LazyLock::new(|| worker("velacord-suggest", answer));
   let option = option(command, parameter);
   if !locked(&MEMORY).typed(&option, typed) {
      return;
   }
   let question = Question {
      option,
      typed: typed.to_owned(),
      channel: super::run::submitted_in(),
   };
   if let Some(ask) = &*ASK
      && ask.send(question).is_err()
   {
      log::error!("built-in commands: nobody asks the plugins for suggestions");
   }
}

fn answer(question: Question) {
   let Question {
      option,
      typed,
      channel,
   } = question;
   if locked(&MEMORY).waits_for(&option, &typed).is_none() {
      return;
   }
   let Some(values) = commands::hints_for(&option, &typed, channel) else {
      return;
   };
   if let Some(asked) = locked(&MEMORY).waits_for(&option, &typed) {
      asked.values = values;
   }
}

fn word_starts(text: &str) -> impl DoubleEndedIterator<Item = usize> {
   text
      .char_indices()
      .filter(|&(at, _)| {
         text[..at]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace)
      })
      .map(|(at, _)| at)
}

fn opens(text: &str, name: &str) -> bool {
   text
      .strip_prefix(name)
      .is_some_and(|after| after.starts_with(':'))
}

pub fn written_for<'a>(line: &'a str, name: &str, names: &[&str]) -> &'a str {
   let Some(start) = word_starts(line).rfind(|&at| opens(&line[at..], name)) else {
      return "";
   };
   let value = &line[start + name.len() + 1..];
   let next =
      word_starts(value).find(|&at| at > 0 && names.iter().any(|name| opens(&value[at..], name)));
   value[..next.unwrap_or(value.len())].trim()
}

#[cfg(test)]
mod tests {
   use super::*;

   fn suggestion(label: &str, value: &str) -> Suggestion {
      Suggestion {
         label: label.to_owned(),
         value: value.to_owned(),
      }
   }

   #[test]
   fn a_value_ends_where_the_next_option_starts() {
      let names = ["text", "count", "who"];
      for (line, name, value) in [
         ("text:Alpha qq count:5 who:<@1> ", "text", "Alpha qq"),
         ("text:Alpha qq count:5 who:<@1> ", "count", "5"),
         ("text:Alpha qq count:5 who:<@1> ", "who", "<@1>"),
         ("count:5", "text", ""),
         ("text:a context:b", "text", "a context:b"),
         ("text:", "text", ""),
         ("text:é count:1", "text", "é"),
         ("text:count:5", "text", "count:5"),
         ("text:a text:b", "text", "b"),
         ("text:a texts", "text", "a texts"),
      ] {
         assert_eq!(written_for(line, name, &names), value, "{name} in {line:?}");
      }
   }

   #[test]
   fn a_plugin_is_asked_once_per_text() {
      let mut memory = Memory::default();
      let city = option("weather", "city");
      assert!(memory.typed(&city, ""));
      assert!(!memory.typed(&city, ""));
      assert!(memory.typed(&city, "Pa"));
      assert!(memory.waits_for(&city, "").is_none());
      memory.waits_for(&city, "Pa").unwrap().values = vec![suggestion("Paris", "1")];
      assert!(memory.typed(&city, "Par"));
      assert_eq!(memory.list(&city), [suggestion("Paris", "1")]);
      assert!(memory.list(&option("weather", "day")).is_empty());
   }

   #[test]
   fn a_picked_label_stays_first_and_keeps_its_value() {
      let mut memory = Memory::default();
      let city = option("weather", "city");
      memory.typed(&city, "P");
      let values = (0..MOST).map(|at| suggestion(&format!("P{at}"), &at.to_string()));
      memory.waits_for(&city, "P").unwrap().values = values.collect();
      memory.list(&city);
      assert_eq!(memory.meant(&city, "P7"), Some("7"));
      assert_eq!(memory.meant(&option("weather", "day"), "P7"), None);
      assert!(!memory.typed(&city, "P7"));
      let listed = memory.list(&city);
      assert_eq!(listed[0], suggestion("P7", "7"));
      assert_eq!(listed.len(), MOST);
      let same = listed.iter().filter(|known| known.label == "P7");
      assert_eq!(same.count(), 1);
   }

   #[test]
   fn the_memory_does_not_grow_forever() {
      let mut memory = Memory::default();
      let city = option("weather", "city");
      for at in 0..=MOST_REMEMBERED {
         memory
            .listed
            .insert((city.clone(), at.to_string()), String::new());
      }
      memory.typed(&city, "x");
      memory.waits_for(&city, "x").unwrap().values = vec![suggestion("Paris", "1")];
      memory.list(&city);
      assert_eq!(memory.listed.len(), 1);
   }
}
