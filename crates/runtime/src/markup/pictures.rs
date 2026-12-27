use super::{
   Emoji,
   Item,
   Span,
   Style,
};

const JOINER: char = '\u{200D}';
const COLORED: char = '\u{FE0F}';
const KEYCAP: char = '\u{20E3}';

const fn shows_a_picture(letter: char) -> bool {
   matches!(
      letter,
      '\u{231A}' | '\u{231B}'
         | '\u{23E9}'..='\u{23F3}'
         | '\u{23F8}'..='\u{23FA}'
         | '\u{2600}'..='\u{27BF}'
         | '\u{2B05}'..='\u{2B07}'
         | '\u{2B1B}' | '\u{2B1C}' | '\u{2B50}' | '\u{2B55}'
         | '\u{1F000}'..='\u{1F0FF}'
         | '\u{1F170}'..='\u{1F251}'
         | '\u{1F300}'..='\u{1FAFF}'
   )
}

const fn flag_half(letter: char) -> bool {
   matches!(letter, '\u{1F1E6}'..='\u{1F1FF}')
}

const fn changes_the_last(letter: char) -> bool {
   matches!(letter, COLORED | KEYCAP | '\u{1F3FB}'..='\u{1F3FF}' | '\u{E0020}'..='\u{E007F}')
}

fn picture(text: &str) -> Option<usize> {
   let mut rest = text.chars();
   let first = rest.next()?;
   let second = rest.clone().next();
   let begins = match first {
      '0'..='9' | '#' | '*' => matches!(second, Some(COLORED | KEYCAP)),
      _ => shows_a_picture(first) || second == Some(COLORED),
   };
   if !begins {
      return None;
   }
   if flag_half(first) {
      let other = second.filter(|&letter| flag_half(letter));
      return Some(first.len_utf8() + other.map_or(0, char::len_utf8));
   }
   loop {
      let mut ahead = rest.clone();
      let more = match ahead.next() {
         Some(JOINER) => ahead.next().is_some_and(shows_a_picture),
         Some(letter) => changes_the_last(letter),
         None => false,
      };
      if !more {
         return Some(text.len() - rest.as_str().len());
      }
      rest = ahead;
   }
}

pub(super) fn cut_out(spans: Vec<Span>) -> Vec<Span> {
   let mut cut = Vec::with_capacity(spans.len());
   for span in spans {
      match &span.item {
         Item::Text(text) if !text.is_ascii() && !span.style.has(Style::CODE) => {
            cut.extend(pieces(text).map(|item| {
               Span {
                  item,
                  style: span.style,
               }
            }));
         },
         _ => cut.push(span),
      }
   }
   cut
}

fn pieces(text: &str) -> impl Iterator<Item = Item> {
   let mut rest = text;
   std::iter::from_fn(move || {
      if let Some(len) = picture(rest) {
         let (shown, after) = rest.split_at(len);
         rest = after;
         return Some(Item::Emoji(Emoji::Unicode(shown.to_owned())));
      }
      let mut starts = rest.char_indices().map(|(at, _)| at);
      let end = starts
         .find(|&at| picture(&rest[at..]).is_some())
         .unwrap_or(rest.len());
      let (words, after) = rest.split_at(end);
      rest = after;
      (!words.is_empty()).then(|| Item::Text(words.to_owned()))
   })
}
