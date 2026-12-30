use std::ops::Range;

use super::{
   Block,
   ClockStyle,
   Emoji,
   Item,
   KindOfLine,
   Line,
   Markup,
   Mention,
   Span,
   Style,
   pictures,
};

const FENCE: &str = "```";
const MOST_BIG_EMOJIS: usize = 30;
const LATEST_SECOND: u64 = 8_640_000_000_000;
const SPECIAL: [char; 10] = ['\\', '`', '<', '[', '@', 'h', '*', '_', '~', '|'];

#[must_use]
pub fn parse(text: &str) -> Markup {
   let mut page = Page::default();
   let mut rest = text;
   while let Some((before, code, after)) = fenced(rest) {
      let before = before.trim_end_matches(' ');
      if !before.is_empty() {
         page.lines(before.strip_suffix('\n').unwrap_or(before));
      }
      page.blocks.push(Block::Code {
         text:  code.to_owned(),
         quote: page.quoted,
      });
      rest = after.strip_prefix('\n').unwrap_or(after);
   }
   if !rest.is_empty() {
      page.lines(rest);
   }
   Markup {
      jumbo:  only_emojis(&page.blocks),
      blocks: page.blocks,
   }
}

fn fenced(text: &str) -> Option<(&str, &str, &str)> {
   let (before, inside) = text.split_once(FENCE)?;
   let (inside, after) = inside.split_once(FENCE)?;
   let language = |line: &str| {
      let fits = |letter: char| letter.is_ascii_alphanumeric() || "_+-.#".contains(letter);
      !line.is_empty() && line.chars().all(fits)
   };
   let code = match inside.split_once('\n') {
      Some((first, code)) if language(first) => code,
      _ => inside,
   };
   (!code.trim().is_empty()).then(|| (before, code.trim_matches('\n'), after))
}

fn only_emojis(blocks: &[Block]) -> bool {
   let mut emojis = 0;
   let fitting = blocks.iter().all(|block| {
      let Block::Line(line) = block else {
         return false;
      };
      line.kind == KindOfLine::Text
         && !line.quote
         && line.bullet == 0
         && line.spans.iter().all(|span| {
            let emoji = matches!(span.item, Item::Emoji(_));
            emojis += usize::from(emoji);
            let gap = matches!(&span.item, Item::Text(text) if text.trim().is_empty());
            span.style.is_plain() && (emoji || gap)
         })
   });
   fitting && emojis > 0 && emojis <= MOST_BIG_EMOJIS
}

#[derive(Default)]
struct Page {
   blocks: Vec<Block>,
   quoted: bool,
}

impl Page {
   fn lines(&mut self, text: &str) {
      for line in text.split('\n') {
         let line = self.line(line);
         self.blocks.push(Block::Line(line));
      }
   }

   fn line(&mut self, text: &str) -> Line {
      let mut line = Line::default();
      let mut rest = text;
      if let Some(quoted) = rest.strip_prefix(">>> ") {
         self.quoted = true;
         rest = quoted;
      } else if let Some(quoted) = rest.strip_prefix("> ") {
         line.quote = true;
         rest = quoted;
      }
      line.quote |= self.quoted;
      if let Some((kind, title)) = title(rest) {
         (line.kind, rest) = (kind, title);
      } else if let Some((depth, entry)) = entry(rest) {
         (line.bullet, rest) = (depth, entry);
      }
      let mut reader = Reader {
         line:  rest,
         spans: Vec::new(),
      };
      reader.read(0..rest.len(), Style::NONE);
      line.spans = pictures::cut_out(reader.spans);
      line
   }
}

const TITLES: [(&str, KindOfLine); 4] = [
   ("# ", KindOfLine::Heading(1)),
   ("## ", KindOfLine::Heading(2)),
   ("### ", KindOfLine::Heading(3)),
   ("-# ", KindOfLine::Subtext),
];

fn title(line: &str) -> Option<(KindOfLine, &str)> {
   let mut titles = TITLES.iter();
   let (kind, title) = titles.find_map(|&(mark, kind)| Some((kind, line.strip_prefix(mark)?)))?;
   (!title.trim().is_empty()).then_some((kind, title))
}

fn entry(line: &str) -> Option<(u8, &str)> {
   let shown = line.trim_start_matches(' ');
   let (mark, entry) = shown.split_once(' ')?;
   let depth = match (line.len() - shown.len()) / 2 {
      0 => 1,
      1 => 2,
      _ => 3,
   };
   matches!(mark, "-" | "*").then_some((depth, entry))
}

struct Sign {
   text:  &'static str,
   style: Style,
}

const SIGNS: [Sign; 7] = [
   Sign::new("***", Style::BOLD.with(Style::ITALIC)),
   Sign::new("**", Style::BOLD),
   Sign::new("*", Style::ITALIC),
   Sign::new("__", Style::UNDERLINE),
   Sign::new("_", Style::ITALIC),
   Sign::new("~~", Style::STRIKE),
   Sign::new("||", Style::SPOILER),
];

const fn in_a_word(byte: u8) -> bool {
   byte.is_ascii_alphanumeric() || byte == b'_'
}

impl Sign {
   const fn new(text: &'static str, style: Style) -> Self {
      Self { text, style }
   }

   const fn letter(&self) -> u8 {
      self.text.as_bytes()[0]
   }

   fn begins(&self, before: Option<u8>, after: Option<u8>) -> bool {
      match self.text {
         "*" => after.is_some_and(|next| next != b'*' && !next.is_ascii_whitespace()),
         "_" => after != Some(b'_') && !before.is_some_and(in_a_word),
         _ => true,
      }
   }

   fn ends(&self, before: u8, after: Option<u8>) -> bool {
      match self.text {
         "***" => true,
         "*" => !before.is_ascii_whitespace(),
         "_" => !after.is_some_and(in_a_word),
         _ => after != Some(self.letter()),
      }
   }

   fn end_in(&self, text: &str) -> Option<usize> {
      let bytes = text.as_bytes();
      let doubled = [self.letter(); 2];
      let mut at = 0;
      while let Some(rest) = bytes.get(at..).filter(|rest| !rest.is_empty()) {
         at += match rest[0] {
            b'\\' => 2,
            b'`' => code(&text[at..]).map_or(1, |(ticks, len)| 2 * ticks + len),
            _ if self.text.len() == 1 && rest.starts_with(&doubled) => 2,
            _ if at > 0
               && rest.starts_with(self.text.as_bytes())
               && self.ends(bytes[at - 1], rest.get(self.text.len()).copied()) =>
            {
               return Some(at);
            },
            _ => 1,
         };
      }
      None
   }
}

fn code(text: &str) -> Option<(usize, usize)> {
   let ticks = if text.starts_with("``") { 2 } else { 1 };
   let (mark, inside) = text.split_at(ticks);
   Some((ticks, inside.find(mark)?))
}

enum Piece<'a> {
   Word(&'a str, Style),
   Item(Item),
   Label(usize),
}

struct Reader<'a> {
   line:  &'a str,
   spans: Vec<Span>,
}

impl<'a> Reader<'a> {
   fn write(&mut self, words: &str, style: Style) {
      match self.spans.last_mut() {
         Some(Span {
            item: Item::Text(text),
            style: last,
         }) if *last == style => text.push_str(words),
         _ => {
            self.spans.push(Span {
               item: Item::Text(words.to_owned()),
               style,
            });
         },
      }
   }

   fn read(&mut self, part: Range<usize>, style: Style) {
      let line = self.line;
      let mut open = [false; SIGNS.len()];
      let mut at = part.start;
      while at < part.end {
         let here = &line[at..part.end];
         let before = line[..at].bytes().next_back();
         if let Some((len, piece)) = piece(here, before) {
            match piece {
               Piece::Word(words, more) => self.write(words, style.with(more)),
               Piece::Item(item) => self.spans.push(Span { item, style }),
               Piece::Label(label) => {
                  self.read(at + 1..at + 1 + label, style.with(Style::LINK));
               },
            }
            at += len;
         } else if let Some((sign, len)) = wrapped(here, before, &mut open) {
            let start = at + sign.text.len();
            self.read(start..start + len, style.with(sign.style));
            at = start + len + sign.text.len();
         } else {
            let first = here.chars().next().map_or(1, char::len_utf8);
            let len = here[first..]
               .find(SPECIAL)
               .map_or(here.len(), |more| first + more);
            self.write(&here[..len], style);
            at += len;
         }
      }
   }
}

fn wrapped(
   here: &str,
   before: Option<u8>,
   open: &mut [bool; SIGNS.len()],
) -> Option<(&'static Sign, usize)> {
   SIGNS.iter().zip(open).find_map(|(sign, open)| {
      let inside = here.strip_prefix(sign.text).filter(|_| !*open)?;
      if !sign.begins(before, inside.bytes().next()) {
         return None;
      }
      let end = sign.end_in(inside);
      *open = end.is_none();
      Some((sign, end?))
   })
}

fn piece(here: &str, before: Option<u8>) -> Option<(usize, Piece<'_>)> {
   match here.as_bytes().first()? {
      b'\\' => {
         let letter = here.get(1..2)?;
         let hidden = letter.bytes().all(|byte| byte.is_ascii_punctuation());
         hidden.then_some((2, Piece::Word(letter, Style::NONE)))
      },
      b'`' => {
         let (ticks, len) = code(here)?;
         let shown = here[ticks..ticks + len].trim();
         let piece = Piece::Word(shown, Style::CODE);
         (!shown.is_empty()).then_some((2 * ticks + len, piece))
      },
      b'<' => {
         let (inside, _) = here[1..].split_once('>')?;
         let piece = match web_page(inside) {
            Some(place) if !place.is_empty() => Piece::Word(inside, Style::LINK),
            _ => Piece::Item(tag(inside)?),
         };
         Some((inside.len() + 2, piece))
      },
      b'[' => {
         let (label, target) = here[1..].split_once("](")?;
         let (target, _) = target.split_once(')')?;
         let fits = !label.is_empty()
            && !label.contains(['\n', '['])
            && web_page(target.trim_matches(['<', '>'])).is_some();
         fits.then_some((label.len() + target.len() + 4, Piece::Label(label.len())))
      },
      b'@' => {
         [("@everyone", Mention::Everyone), ("@here", Mention::Here)]
            .into_iter()
            .find(|(name, _)| here.starts_with(name))
            .map(|(name, mention)| (name.len(), Piece::Item(Item::Mention(mention))))
      },
      b'h' if !before.is_some_and(|byte| byte.is_ascii_alphanumeric()) => {
         let word = here
            .split(|letter: char| letter.is_whitespace() || letter == '<')
            .next()?;
         let link = word.trim_end_matches(['.', ',', ':', ';', '!', '?', ')', '"', '\'']);
         let place = web_page(link).filter(|place| !place.is_empty());
         place.map(|_| (link.len(), Piece::Word(link, Style::LINK)))
      },
      _ => None,
   }
}

fn web_page(text: &str) -> Option<&str> {
   let mut schemes = ["https://", "http://"].into_iter();
   let place = schemes.find_map(|scheme| text.strip_prefix(scheme))?;
   (!place.contains(char::is_whitespace)).then_some(place)
}

fn number(text: &str) -> Option<u64> {
   let digits = text.bytes().all(|byte| byte.is_ascii_digit());
   text.parse().ok().filter(|_| digits)
}

fn tag(inside: &str) -> Option<Item> {
   let (kind, rest) = inside.split_at_checked(1)?;
   let item = match kind {
      "@" => {
         Item::Mention(match rest.strip_prefix('&') {
            Some(role) => Mention::Role(number(role)?),
            None => Mention::User(number(rest.strip_prefix('!').unwrap_or(rest))?),
         })
      },
      "#" => Item::Mention(Mention::Channel(number(rest)?)),
      ":" => Item::Emoji(custom_emoji(rest, false)?),
      "a" => Item::Emoji(custom_emoji(rest.strip_prefix(':')?, true)?),
      "t" => {
         let time = rest.strip_prefix(':')?;
         let (secs, letter) = time.split_once(':').unwrap_or((time, "f"));
         let secs = secs.parse::<i64>().ok()?;
         let style = ClockStyle::of(letter)?;
         if secs.unsigned_abs() > LATEST_SECOND {
            return None;
         }
         Item::Time { secs, style }
      },
      "/" => {
         let (name, id) = rest.rsplit_once(':')?;
         number(id).filter(|_| !name.is_empty())?;
         Item::Command(name.to_owned())
      },
      "i" => {
         Item::Page(match rest.strip_prefix("d:")? {
            "browse" => "Browse Channels",
            "customize" => "Channels & Roles",
            "guide" => "Server Guide",
            "linked-roles" => "Linked Roles",
            _ => return None,
         })
      },
      _ => return None,
   };
   Some(item)
}

fn custom_emoji(text: &str, animated: bool) -> Option<Emoji> {
   let (name, id) = text.split_once(':')?;
   let id = number(id)?;
   let fits = !name.is_empty() && name.bytes().all(in_a_word);
   fits.then(|| {
      Emoji::Custom {
         id,
         name: name.to_owned(),
         animated,
      }
   })
}
