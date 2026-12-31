use std::ops::Range;

use velacord_sdk::links::room_behind;

const MARKS: &str = "||";
const SCHEMES: [&str; 2] = ["https://", "http://"];

struct Link {
   address: Range<usize>,
   shown:   Range<usize>,
}

fn address_end(text: &str, start: usize) -> usize {
   let length = text[start..]
      .find(|letter: char| letter.is_whitespace() || matches!(letter, '<' | '>' | '|' | '"' | '`'))
      .unwrap_or(text.len() - start);
   let mut address = &text[start..start + length];
   loop {
      let trimmed = address.trim_end_matches(['.', ',', ';', ':', '!', '?', '\'', '*', '~']);
      let shorter = match trimmed.strip_suffix(')') {
         Some(inside) if !inside.contains('(') => inside,
         _ => trimmed,
      };
      if shorter.len() == address.len() {
         return start + address.len();
      }
      address = shorter;
   }
}

fn labelled(text: &str, address: &Range<usize>) -> Option<Range<usize>> {
   let label = text[..address.start].strip_suffix("](")?;
   let start = label.rfind('[')?;
   text[address.end..]
      .starts_with(')')
      .then(|| start..address.end + 1)
}

fn links_in(text: &str) -> Vec<Link> {
   let mut links: Vec<Link> = Vec::new();
   for (start, _) in text.match_indices("http") {
      let has_scheme = SCHEMES
         .iter()
         .any(|scheme| text[start..].starts_with(scheme));
      let is_new = links.last().is_none_or(|last| last.shown.end <= start);
      let shows_no_preview = text[..start].ends_with('<');
      if !has_scheme || !is_new || shows_no_preview {
         continue;
      }
      let address = start..address_end(text, start);
      let shown = labelled(text, &address).unwrap_or_else(|| address.clone());
      links.push(Link { address, shown });
   }
   links
}

fn hidden(part: &str) -> String {
   format!("{MARKS}{part}{}{MARKS}", room_behind(part))
}

fn is_covered(text: &str, at: usize) -> bool {
   text[..at].matches(MARKS).count() % 2 == 1 && text[at..].contains(MARKS)
}

pub struct Covered {
   pub text:  String,
   pub parts: Vec<String>,
}

pub fn cover_links(text: &str, previews: &[String]) -> Option<Covered> {
   let links = links_in(text);
   let is_known = |link: &Link| {
      previews
         .iter()
         .any(|preview| *preview == text[link.address.clone()])
   };
   let all_known = previews.iter().all(|preview| {
      links
         .iter()
         .any(|link| *preview == text[link.address.clone()])
   });
   let mut out = String::with_capacity(text.len() + 8);
   let mut parts = Vec::new();
   let mut copied = 0;
   for link in &links {
      if is_covered(text, link.shown.start) || (all_known && !is_known(link)) {
         continue;
      }
      let part = &text[link.shown.clone()];
      out.push_str(&text[copied..link.shown.start]);
      out.push_str(&hidden(part));
      copied = link.shown.end;
      parts.push(part.to_owned());
   }
   if parts.is_empty() {
      return None;
   }
   out.push_str(&text[copied..]);
   Some(Covered { text: out, parts })
}

pub fn uncover(text: &str, parts: &[String]) -> String {
   parts.iter().fold(text.to_owned(), |current, part| {
      current.replacen(&hidden(part), part, 1)
   })
}

#[cfg(test)]
mod tests {
   use super::*;

   const GIF: &str = "https://tenor.com/view/cat-1";

   fn covered(text: &str, previews: &[&str]) -> Option<String> {
      let previews = previews
         .iter()
         .map(|&preview| preview.to_owned())
         .collect::<Vec<_>>();
      cover_links(text, &previews).map(|covered| covered.text)
   }

   #[test]
   fn covers_only_the_link_with_the_preview() {
      let text = format!("see {GIF}, and https://a.b/c");
      assert_eq!(
         covered(&text, &[GIF]),
         Some(format!("see ||{GIF} ||, and https://a.b/c"))
      );
   }

   #[test]
   fn covers_every_link_when_the_preview_has_another_address() {
      assert_eq!(
         covered("https://a.b/c https://d.e", &[GIF]),
         Some("||https://a.b/c || ||https://d.e ||".to_owned())
      );
   }

   #[test]
   fn covers_a_named_link_as_a_whole() {
      assert_eq!(
         covered(&format!("[cat]({GIF})"), &[GIF]),
         Some(format!("||[cat]({GIF}) ||"))
      );
   }

   #[test]
   fn leaves_covered_and_silenced_links_alone() {
      assert_eq!(covered(&format!("||{GIF}||"), &[GIF]), None);
      assert_eq!(covered(&format!("<{GIF}>"), &[GIF]), None);
   }

   #[test]
   fn an_edit_gets_its_plain_link_back() {
      let text = format!("look {GIF} now");
      let hidden = cover_links(&text, &[GIF.to_owned()]).expect("the link is covered");
      assert_eq!(uncover(&hidden.text, &hidden.parts), text);
   }
}
