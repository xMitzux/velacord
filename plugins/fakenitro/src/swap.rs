#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Written<'text> {
   Code(u64),
   Name(&'text str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit<'text> {
   pub start:   usize,
   pub end:     usize,
   pub written: Written<'text>,
}

fn word(text: &str) -> Option<&str> {
   let end = text
      .find(|letter: char| !letter.is_ascii_alphanumeric() && letter != '_')
      .unwrap_or(text.len());
   (end > 0).then(|| &text[..end])
}

fn code(text: &str) -> Option<(usize, u64)> {
   let named = text
      .strip_prefix("<a:")
      .or_else(|| text.strip_prefix("<:"))?;
   let behind_name = named.strip_prefix(word(named)?)?.strip_prefix(':')?;
   let digits = word(behind_name)?;
   let rest = behind_name.strip_prefix(digits)?.strip_prefix('>')?;
   Some((text.len() - rest.len(), digits.parse().ok()?))
}

fn name(text: &str) -> Option<(usize, &str)> {
   let name = word(text.strip_prefix(':')?)?;
   let rest = text[1 + name.len()..].strip_prefix(':')?;
   let digit_behind = rest.starts_with(|letter: char| letter.is_ascii_digit());
   (!digit_behind).then(|| (name.len() + 2, name))
}

fn ticks(text: &str) -> usize {
   text.len() - text.trim_start_matches('`').len()
}

fn block_length(text: &str) -> Option<usize> {
   let mut inside = text.strip_prefix("```")?.chars();
   inside.next()?;
   let rest = inside.as_str();
   Some(text.len() - rest.len() + rest.find("```")? + 3)
}

fn inline_length(text: &str) -> Option<usize> {
   let opening = ticks(text);
   (1..=opening).rev().find_map(|size| {
      let mut at = opening;
      loop {
         at += text[at..].find('`')?;
         let closing = ticks(&text[at..]);
         at += closing;
         if closing == size {
            return Some(at);
         }
      }
   })
}

fn code_length(text: &str) -> usize {
   block_length(text)
      .or_else(|| inline_length(text))
      .unwrap_or_else(|| ticks(text))
}

pub fn hits(text: &str) -> Vec<Hit<'_>> {
   let mut found = Vec::new();
   let mut before = None;
   let mut at = 0;
   while let Some(letter) = text[at..].chars().next() {
      let rest = &text[at..];
      if letter == '`' && before != Some('\\') {
         at += code_length(rest);
         before = Some(letter);
         continue;
      }
      let hit = match (letter, before) {
         (_, Some('\\')) | (':', Some('<')) => None,
         ('<', _) => code(rest).map(|(length, id)| (length, Written::Code(id))),
         (':', _) => name(rest).map(|(length, name)| (length, Written::Name(name))),
         _ => None,
      };
      let length = match hit {
         Some((length, written)) => {
            found.push(Hit {
               start: at,
               end: at + length,
               written,
            });
            length
         },
         None => letter.len_utf8(),
      };
      at += length;
      before = text[..at].chars().next_back();
   }
   found
}

pub fn swap<'text>(
   text: &'text str,
   mut replacement: impl FnMut(&Hit<'text>, (bool, bool)) -> Option<String>,
) -> Option<String> {
   let mut out = String::with_capacity(text.len());
   let mut copied = 0;
   for hit in hits(text) {
      let touches_link = copied > 0 && copied == hit.start;
      let before =
         !touches_link && text[..hit.start].ends_with(|letter: char| !letter.is_whitespace());
      let after = text[hit.end..].starts_with(|letter: char| !letter.is_whitespace());
      if let Some(fresh) = replacement(&hit, (before, after)) {
         out.push_str(&text[copied..hit.start]);
         out.push_str(&fresh);
         copied = hit.end;
      }
   }
   (copied > 0).then(|| out + &text[copied..])
}

#[cfg(test)]
mod tests {
   use super::*;

   fn written(text: &str) -> Vec<Written<'_>> {
      hits(text).into_iter().map(|hit| hit.written).collect()
   }

   #[test]
   fn codes_and_typed_names_are_found() {
      assert_eq!(written("a <:cat:12> <a:dog:34> :bird:!"), [
         Written::Code(12),
         Written::Code(34),
         Written::Name("bird"),
      ]);
      let hit = hits("é :a:")[0];
      assert_eq!((hit.start, hit.end), (3, 6));
   }

   #[test]
   fn times_links_and_escaped_ones_are_no_emojis() {
      for text in [
         "at 12:30:45",
         "https://example.com/a:b",
         "\\:cat:",
         "\\<:cat:12>",
         ":not closed",
         "::",
         ":ä:",
         "<:cat:>",
         "<:cat:99999999999999999999999>",
      ] {
         assert_eq!(written(text), [], "{text}");
      }
   }

   #[test]
   fn nothing_inside_code_is_found() {
      for text in [
         "`:cat:`",
         "`<:cat:12>`",
         "`a\n:cat:`",
         "``:cat: ` :cat:``",
         "``:cat:`",
         "```:cat:```",
         "```rust\nlet a = \":cat:\";\n\n`:cat:`\n```",
         "````:cat:```",
         "```é``` `:cat:`",
      ] {
         assert_eq!(written(text), [], "{text}");
      }
   }

   #[test]
   fn emojis_next_to_code_are_found() {
      for text in [
         "`a` :cat:",
         ":cat: ```a```",
         "```a```:cat:`b`",
         "a ` :cat:",
         "``` :cat:",
         "\\`:cat:",
         "`a`:cat:``b``",
      ] {
         assert_eq!(written(text), [Written::Name("cat")], "{text}");
      }
      let swapped = swap("`:cat:` :cat:", |_, _| Some("LINK".to_owned()));
      assert_eq!(swapped.as_deref(), Some("`:cat:` LINK"));
   }

   #[test]
   fn a_link_never_touches_other_text() {
      let linked = |text: &str| {
         swap(text, |_, (before, after)| {
            Some(format!(
               "{}LINK{}",
               if before { " " } else { "" },
               if after { " " } else { "" }
            ))
         })
      };
      assert_eq!(linked("hi:cat:there").as_deref(), Some("hi LINK there"));
      assert_eq!(linked(":cat:").as_deref(), Some("LINK"));
      assert_eq!(linked(":cat::cat:").as_deref(), Some("LINK LINK"));
      assert_eq!(linked("a :cat: b").as_deref(), Some("a LINK b"));
      assert_eq!(linked("nothing here"), None);
   }

   #[test]
   fn what_is_not_replaced_stays_as_it_was_written() {
      let only_dogs = swap(":cat: :dog::cat:", |hit, _| {
         (hit.written == Written::Name("dog")).then(|| "D".to_owned())
      });
      assert_eq!(only_dogs.as_deref(), Some(":cat: D:cat:"));
   }
}
