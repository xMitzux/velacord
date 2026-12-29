#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sort {
   ZeroWidth,
   Direction,
   Other,
}

#[derive(Default)]
pub struct Report {
   pub zero_width: usize,
   pub direction:  usize,
   pub tags:       usize,
   pub selectors:  usize,
   pub other:      usize,
   pub tag_text:   String,
   pub data_text:  String,
   pub marked:     String,
   pub cleaned:    String,
}

impl Report {
   pub const fn total(&self) -> usize {
      self.zero_width + self.direction + self.tags + self.selectors + self.other
   }
}

const BLACK_FLAG: char = '\u{1F3F4}';
const CANCEL_TAG: char = '\u{E007F}';
const LONGEST_FLAG_TAGS: usize = 8;

fn selector(ch: char) -> Option<u8> {
   match u32::from(ch) {
      code @ 0xFE00..=0xFE0F => u8::try_from(code - 0xFE00).ok(),
      code @ 0xE0100..=0xE01EF => u8::try_from(code - 0xE0100 + 16).ok(),
      _ => None,
   }
}

const fn is_tag(ch: char) -> bool {
   matches!(ch as u32, 0xE0000..=0xE007F)
}

fn sort(ch: char) -> Option<(Sort, &'static str)> {
   let name = match ch {
      '\u{200B}' => "ZWSP",
      '\u{200C}' => "ZWNJ",
      '\u{200D}' => "ZWJ",
      '\u{2060}' => "WJ",
      '\u{FEFF}' => "BOM",
      '\u{180E}' => "MVS",
      '\u{2061}'..='\u{2064}' => "INVISIBLE OPERATOR",
      _ => "",
   };
   if !name.is_empty() {
      return Some((Sort::ZeroWidth, name));
   }
   let name = match ch {
      '\u{202A}' => "LRE",
      '\u{202B}' => "RLE",
      '\u{202C}' => "PDF",
      '\u{202D}' => "LRO",
      '\u{202E}' => "RLO",
      '\u{2066}' => "LRI",
      '\u{2067}' => "RLI",
      '\u{2068}' => "FSI",
      '\u{2069}' => "PDI",
      _ => "",
   };
   if !name.is_empty() {
      return Some((Sort::Direction, name));
   }
   let name = match ch {
      '\u{00AD}' => "SOFT HYPHEN",
      '\u{034F}' => "CGJ",
      '\u{061C}' => "ALM",
      '\u{200E}' => "LRM",
      '\u{200F}' => "RLM",
      '\u{115F}' | '\u{1160}' | '\u{3164}' | '\u{FFA0}' => "FILLER",
      '\u{206A}'..='\u{206F}' => "FORMAT",
      '\u{FFF9}'..='\u{FFFB}' => "ANNOTATION",
      '\u{1D173}'..='\u{1D17A}' => "FORMAT",
      _ => return None,
   };
   Some((Sort::Other, name))
}

fn right_to_left(text: &str) -> bool {
   text
      .chars()
      .any(|ch| matches!(u32::from(ch), 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFC))
}

fn joins_letters(before: Option<char>, after: Option<char>) -> bool {
   let visible = |ch: Option<char>| {
      ch.is_some_and(|ch| {
         !ch.is_ascii()
            && sort(ch).is_none()
            && !is_tag(ch)
            && (selector(ch).is_none() || matches!(ch, '\u{FE0E}' | '\u{FE0F}'))
            && !ch.is_whitespace()
      })
   };
   visible(before) && visible(after)
}

struct Walk<'a> {
   chars: &'a [char],
   rtl:   bool,
}

impl Walk<'_> {
   fn flag_tags(&self, start: usize, end: usize) -> bool {
      let before = start
         .checked_sub(1)
         .and_then(|at| self.chars.get(at))
         .copied();
      before == Some(BLACK_FLAG)
         && self.chars.get(end - 1) == Some(&CANCEL_TAG)
         && end - start <= LONGEST_FLAG_TAGS
         && self.chars[start..end - 1]
            .iter()
            .all(|ch| matches!(u32::from(*ch), 0xE0030..=0xE0039 | 0xE0061..=0xE007A))
   }

   fn harmless(&self, at: usize, ch: char, kind: Sort) -> bool {
      let before = at
         .checked_sub(1)
         .and_then(|prev| self.chars.get(prev))
         .copied();
      let after = self.chars.get(at + 1).copied();
      match ch {
         '\u{200C}' | '\u{200D}' => joins_letters(before, after),
         '\u{200E}' | '\u{200F}' | '\u{061C}' => self.rtl,
         _ => kind == Sort::Direction && self.rtl && matches!(ch, '\u{2066}'..='\u{2069}'),
      }
   }
}

fn decode_bytes(bytes: &[u8]) -> Option<String> {
   let text = std::str::from_utf8(bytes).ok()?;
   let readable = text
      .chars()
      .all(|ch| !ch.is_control() || matches!(ch, '\n' | '\r' | '\t'));
   (readable && text.chars().any(char::is_alphanumeric)).then(|| text.to_owned())
}

pub fn scan(text: &str) -> Report {
   let chars = text.chars().collect::<Vec<_>>();
   let walk = Walk {
      chars: &chars,
      rtl:   right_to_left(text),
   };
   let mut report = Report::default();
   let mut at = 0;
   while at < chars.len() {
      let ch = chars[at];
      if is_tag(ch) {
         let start = at;
         while at < chars.len() && is_tag(chars[at]) {
            at += 1;
         }
         if walk.flag_tags(start, at) {
            for tag in &chars[start..at] {
               report.marked.push(*tag);
               report.cleaned.push(*tag);
            }
            continue;
         }
         let decoded = chars[start..at]
            .iter()
            .filter_map(|tag| {
               let plain = u32::from(*tag) - 0xE0000;
               (0x20..0x7F)
                  .contains(&plain)
                  .then(|| char::from_u32(plain))
                  .flatten()
            })
            .collect::<String>();
         report.tags += at - start;
         if !decoded.is_empty() {
            if !report.tag_text.is_empty() {
               report.tag_text.push('\n');
            }
            report.tag_text.push_str(&decoded);
            report.marked.push_str(&format!("⟦tags: {decoded}⟧"));
         } else {
            report.marked.push_str("⟦tags⟧");
         }
         continue;
      }
      if selector(ch).is_some() {
         let start = at;
         while at < chars.len() && selector(chars[at]).is_some() {
            at += 1;
         }
         let run = &chars[start..at];
         if run.len() == 1 && matches!(run[0], '\u{FE0E}' | '\u{FE0F}' | '\u{FE00}'..='\u{FE0D}') {
            report.marked.push(run[0]);
            report.cleaned.push(run[0]);
            continue;
         }
         report.selectors += run.len();
         let bytes = run
            .iter()
            .filter_map(|ch| selector(*ch))
            .collect::<Vec<_>>();
         match decode_bytes(&bytes) {
            Some(decoded) => {
               if !report.data_text.is_empty() {
                  report.data_text.push('\n');
               }
               report.data_text.push_str(&decoded);
               report.marked.push_str(&format!("⟦data: {decoded}⟧"));
            },
            None => {
               report
                  .marked
                  .push_str(&format!("⟦{} selectors⟧", run.len()))
            },
         }
         continue;
      }
      match sort(ch) {
         Some((kind, name)) if !walk.harmless(at, ch, kind) => {
            match kind {
               Sort::ZeroWidth => report.zero_width += 1,
               Sort::Direction => report.direction += 1,
               Sort::Other => report.other += 1,
            }
            report.marked.push_str(&format!("⟦{name}⟧"));
         },
         _ => {
            report.marked.push(ch);
            report.cleaned.push(ch);
         },
      }
      at += 1;
   }
   report
}

pub fn suspicious(text: &str) -> bool {
   let quick = text
      .chars()
      .any(|ch| !ch.is_ascii() && (sort(ch).is_some() || is_tag(ch) || selector(ch).is_some()));
   quick && scan(text).total() > 0
}
