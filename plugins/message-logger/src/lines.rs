use crate::{
   markup::{
      self,
      Clock,
      Known,
   },
   memory::Change,
};

const MARKDOWN: &str = "\\*_~|`<>[]#-:@";
const EMPTY: &str = "(empty)";

fn time_mark(at: u64) -> String {
   format!("<t:{}:t>", at / 1000)
}

fn escaped(name: &str) -> String {
   name.chars().fold(String::new(), |mut escaped, sign| {
      if MARKDOWN.contains(sign) {
         escaped.push('\\');
      }
      escaped.push(sign);
      escaped
   })
}

fn swallows_the_rest(text: &str) -> bool {
   let last = text.lines().last().unwrap_or_default().trim_start();
   last.starts_with('#') || last.starts_with("-# ") || text.trim_end().ends_with("```")
}

fn right_to_left(text: &str) -> bool {
   text.chars().any(
      |letter| matches!(u32::from(letter), 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFC),
   )
}

fn before_the_note(text: &str) -> &'static str {
   if right_to_left(text) {
      "\n"
   } else {
      " \u{b7} "
   }
}

fn with_markdown(change: &Change) -> String {
   let time = time_mark(change.at);
   if change.removed {
      return format!(
         "Removed {}{}{time}",
         escaped(&change.text),
         before_the_note(&change.text)
      );
   }
   if change.text.trim().is_empty() {
      return format!("{EMPTY} \u{b7} edited {time}");
   }
   if swallows_the_rest(&change.text) {
      return format!("{}\nedited {time}", change.text);
   }
   format!(
      "{}{}edited {time}",
      change.text,
      before_the_note(&change.text)
   )
}

fn without_markdown(
   change: &Change,
   names: &impl Known,
   clock: Clock,
   time: fn(u64) -> String,
) -> String {
   let time = time(change.at);
   if change.removed {
      return format!(
         "Removed {}{}{time}",
         change.text,
         before_the_note(&change.text)
      );
   }
   let text = markup::plain(&change.text, names, clock);
   let text = if text.trim().is_empty() {
      EMPTY
   } else {
      text.as_str()
   };
   format!("{text}{}edited {time}", before_the_note(text))
}

pub fn earlier_marked(changes: &[Change]) -> String {
   changes
      .iter()
      .map(with_markdown)
      .collect::<Vec<_>>()
      .join("\n")
}

pub fn earlier_plain(
   changes: &[Change],
   names: &impl Known,
   clock: Clock,
   time: fn(u64) -> String,
) -> String {
   changes
      .iter()
      .map(|change| without_markdown(change, names, clock, time))
      .collect::<Vec<_>>()
      .join("\n")
}

pub fn deleted_marked(at: u64) -> String {
   format!("Deleted \u{b7} {}", time_mark(at))
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::markup::Mention;

   struct Nobody;

   impl Known for Nobody {
      fn name(&self, _mention: Mention) -> Option<&str> {
         None
      }
   }

   fn change(text: &str, removed: bool) -> Change {
      Change {
         text: text.to_owned(),
         removed,
         at: 1_765_000_000_000,
         since: None,
      }
   }

   #[test]
   fn the_note_never_becomes_part_of_a_heading_or_code() {
      let lines = earlier_marked(&[
         change("**see** you", false),
         change("hi\n# Big", false),
         change("-# small", false),
         change("```\nx\n```", false),
         change("  ", false),
      ]);
      assert_eq!(
         lines,
         "**see** you \u{b7} edited <t:1765000000:t>\nhi\n# Big\nedited <t:1765000000:t>\n-# small\nedited <t:1765000000:t>\n```\nx\n```\nedited <t:1765000000:t>\n(empty) \u{b7} edited <t:1765000000:t>"
      );
   }

   #[test]
   fn a_file_name_is_never_read_as_markdown() {
      assert_eq!(
         earlier_marked(&[change("my_cool_file.png, @everyone", true)]),
         "Removed my\\_cool\\_file.png, \\@everyone \u{b7} <t:1765000000:t>"
      );
   }

   #[test]
   fn text_from_right_to_left_gets_the_note_on_its_own_line() {
      let changes = [
         change("\u{645}\u{631}\u{62d}\u{628}\u{627}", false),
         change("\u{5e9}\u{5dc}\u{5d5}\u{5dd}", true),
      ];
      assert_eq!(
         earlier_marked(&changes),
         "\u{645}\u{631}\u{62d}\u{628}\u{627}\nedited <t:1765000000:t>\nRemoved \u{5e9}\u{5dc}\u{5d5}\u{5dd}\n<t:1765000000:t>"
      );
      let clock = Clock {
         now:    0,
         offset: |_| None,
      };
      assert_eq!(
         earlier_plain(&changes, &Nobody, clock, |_| "05:46".to_owned()),
         "\u{645}\u{631}\u{62d}\u{628}\u{627}\nedited 05:46\nRemoved \u{5e9}\u{5dc}\u{5d5}\u{5dd}\n05:46"
      );
   }

   #[test]
   fn plain_lines_have_no_signs() {
      let clock = Clock {
         now:    0,
         offset: |_| None,
      };
      let lines = earlier_plain(
         &[
            change("**see** <@1>", false),
            change("", false),
            change("a_b_c.png", true),
         ],
         &Nobody,
         clock,
         |_| "05:46".to_owned(),
      );
      assert_eq!(
         lines,
         "see @unknown-user \u{b7} edited 05:46\n(empty) \u{b7} edited 05:46\nRemoved a_b_c.png \u{b7} 05:46"
      );
   }
}
