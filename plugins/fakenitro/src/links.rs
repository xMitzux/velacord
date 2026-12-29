use std::ops::Range;

use velacord_sdk::menus;

use super::library::{
   Emoji,
   Library,
   Sticker,
};

const HOSTS: [&str; 2] = ["cdn.discordapp.com/", "media.discordapp.net/"];
const EMOJI_ENDINGS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "gif"];
const STICKER_ENDINGS: [&str; 5] = ["png", "webp", "gif", "apng", "json"];
const ID_DIGITS: Range<usize> = 15..23;
const LONGEST_NAME: usize = 32;
const SHORTEST_EMOJI_NAME: usize = 2;

#[derive(Clone, Copy)]
pub struct Wanted {
   pub emojis:   bool,
   pub stickers: bool,
   pub gifs:     bool,
}

impl Wanted {
   pub const fn anything(self) -> bool {
      self.emojis || self.stickers || self.gifs
   }
}

#[derive(Default)]
pub struct Shown {
   pub text:     String,
   pub stickers: Vec<menus::Sticker>,
   pub ids:      Vec<u64>,
}

pub const fn is_invisible(letter: char) -> bool {
   matches!(
      letter,
      '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{2800}' | '\u{FEFF}'
   )
}

fn percent_encoded(text: &str) -> String {
   let mut out = String::with_capacity(text.len());
   for byte in text.bytes() {
      if byte.is_ascii_alphanumeric() || b"-_.!~*'".contains(&byte) {
         out.push(char::from(byte));
      } else {
         out.push_str(&format!("%{byte:02X}"));
      }
   }
   out
}

fn percent_decoded(text: &str) -> Option<String> {
   let mut bytes = Vec::with_capacity(text.len());
   let mut rest = text.bytes();
   while let Some(byte) = rest.next() {
      bytes.push(match byte {
         b'+' => b' ',
         b'%' => {
            let digit = |byte: Option<u8>| char::from(byte?).to_digit(16);
            u8::try_from(digit(rest.next())? * 16 + digit(rest.next())?).ok()?
         },
         other => other,
      });
   }
   String::from_utf8(bytes).ok()
}

pub fn emoji_address(emoji: &Emoji, size: &str) -> String {
   let ending = if emoji.animated { "gif" } else { "webp" };
   format!(
      "https://cdn.discordapp.com/emojis/{}.{ending}?size={size}&name={}&lossless=true",
      emoji.id,
      percent_encoded(&emoji.name)
   )
}

pub fn sticker_address(id: u64, sticker: &Sticker, size: &str) -> String {
   let ending = if sticker.format == menus::Sticker::GIF {
      "gif"
   } else {
      "png"
   };
   format!(
      "https://media.discordapp.net/stickers/{id}.{ending}?size={size}&name={}",
      percent_encoded(&sticker.name)
   )
}

pub fn named_link(pattern: &str, name: &str, address: String) -> String {
   let label = pattern.replace("{{NAME}}", name);
   if label.is_empty() {
      address
   } else {
      format!("[{label}]({address})")
   }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
   Emoji,
   Sticker,
}

struct Picture<'text> {
   kind:   Kind,
   id:     u64,
   ending: String,
   query:  &'text str,
   length: usize,
}

fn strip<'text>(text: &'text str, start: &str) -> Option<&'text str> {
   let (head, rest) = text.split_at_checked(start.len())?;
   head.eq_ignore_ascii_case(start).then_some(rest)
}

fn without_scheme(text: &str) -> Option<&str> {
   strip(text, "https://").or_else(|| strip(text, "http://"))
}

fn length_while(text: &str, wanted: impl Fn(char) -> bool) -> usize {
   text.find(|letter| !wanted(letter)).unwrap_or(text.len())
}

fn picture(text: &str) -> Option<Picture<'_>> {
   let address = without_scheme(text)?;
   let path = HOSTS.iter().find_map(|host| strip(address, host))?;
   let (kind, file) = strip(path, "emojis/")
      .map(|file| (Kind::Emoji, file))
      .or_else(|| strip(path, "stickers/").map(|file| (Kind::Sticker, file)))?;
   let digits = length_while(file, |letter| letter.is_ascii_digit());
   if !ID_DIGITS.contains(&digits) {
      return None;
   }
   let id = file[..digits].parse().ok()?;
   let behind = file[digits..].strip_prefix('.')?;
   let (ending, rest) = behind.split_at(length_while(behind, char::is_alphanumeric));
   let ending = ending.to_ascii_lowercase();
   let known = match kind {
      Kind::Emoji => EMOJI_ENDINGS,
      Kind::Sticker => STICKER_ENDINGS,
   };
   if !known.contains(&ending.as_str()) {
      return None;
   }
   let extra = if rest.starts_with(['?', '#']) {
      length_while(rest, |letter| {
         !letter.is_whitespace() && !matches!(letter, ')' | '<' | '>')
      })
   } else {
      0
   };
   Some(Picture {
      kind,
      id,
      ending,
      query: &rest[..extra],
      length: text.len() - rest.len() + extra,
   })
}

fn labelled(text: &str) -> Option<(&str, &str)> {
   let (label, rest) = text.strip_prefix('[')?.split_once(']')?;
   (!label.contains('\n')).then_some((label, rest.strip_prefix('(')?))
}

fn value_of(query: &str, wanted: &str) -> Option<String> {
   let pairs = query.strip_prefix('?')?;
   let pairs = pairs.split('#').next().unwrap_or(pairs);
   let (_, value) = pairs
      .split('&')
      .filter_map(|pair| pair.split_once('='))
      .filter(|(key, _)| key.eq_ignore_ascii_case(wanted))
      .last()?;
   Some(percent_decoded(value).unwrap_or_else(|| value.to_owned()))
}

fn emoji_name(text: &str) -> Option<String> {
   let name = text
      .chars()
      .filter(|letter| letter.is_ascii_alphanumeric() || *letter == '_')
      .take(LONGEST_NAME)
      .collect::<String>();
   (name.len() >= SHORTEST_EMOJI_NAME).then_some(name)
}

fn sticker_name(text: &str) -> Option<String> {
   let seen = text
      .chars()
      .filter(|letter| !is_invisible(*letter))
      .collect::<String>();
   let name = seen.trim().chars().take(LONGEST_NAME).collect::<String>();
   (!name.is_empty()).then_some(name)
}

fn emoji_code(picture: &Picture<'_>, label: Option<&str>, known: Option<&Emoji>) -> String {
   let asked = value_of(picture.query, "animated").map(|value| value.to_ascii_lowercase());
   let moves = picture.ending == "gif"
      || match asked.as_deref() {
         Some("true" | "1") => true,
         Some("false") => false,
         _ => known.is_some_and(|emoji| emoji.animated),
      };
   let name = value_of(picture.query, "name")
      .and_then(|name| emoji_name(&name))
      .or_else(|| known.and_then(|emoji| emoji_name(&emoji.name)))
      .or_else(|| label.and_then(emoji_name))
      .unwrap_or_else(|| "emoji".to_owned());
   format!("<{}:{name}:{}>", if moves { "a" } else { "" }, picture.id)
}

fn sticker_item(
   picture: &Picture<'_>,
   label: Option<&str>,
   known: Option<&Sticker>,
) -> menus::Sticker {
   if let Some(sticker) = known {
      return menus::Sticker {
         id:     picture.id,
         name:   sticker.name.clone(),
         format: sticker.format,
      };
   }
   let format = match picture.ending.as_str() {
      "gif" => menus::Sticker::GIF,
      "json" => menus::Sticker::LOTTIE,
      "apng" => menus::Sticker::APNG,
      _ if value_of(picture.query, "animated")
         .is_some_and(|value| value.eq_ignore_ascii_case("true")) =>
      {
         menus::Sticker::APNG
      },
      _ => menus::Sticker::PNG,
   };
   menus::Sticker {
      id: picture.id,
      name: value_of(picture.query, "name")
         .and_then(|name| sticker_name(&name))
         .or_else(|| label.and_then(sticker_name))
         .unwrap_or_else(|| "Sticker".to_owned()),
      format,
   }
}

fn next_code(text: &str) -> Option<Range<usize>> {
   let mut from = 0;
   while let Some(found) = text[from..].find('`') {
      let start = from + found;
      let block = text[start..].starts_with("```");
      let fence = if block { "```" } else { "`" };
      let inside = &text[start + fence.len()..];
      let reach = if block {
         inside
      } else {
         inside.split('\n').next().unwrap_or_default()
      };
      if let Some(length) = reach.find(fence).filter(|length| *length > 0) {
         return Some(start..start + length + 2 * fence.len());
      }
      from = start + fence.len();
   }
   None
}

fn outside_code(text: &str, mut change: impl FnMut(&str) -> String) -> String {
   let mut out = String::with_capacity(text.len());
   let mut rest = text;
   while let Some(code) = next_code(rest) {
      out.push_str(&change(&rest[..code.start]));
      out.push_str(&rest[code.clone()]);
      rest = &rest[code.end..];
   }
   out.push_str(&change(rest));
   out
}

fn replaced(
   text: &str,
   mut link_at: impl FnMut(&str, Option<char>) -> Option<(usize, String)>,
) -> String {
   let mut out = String::with_capacity(text.len());
   let mut before = None;
   let mut at = 0;
   while let Some(letter) = text[at..].chars().next() {
      let length = match link_at(&text[at..], before) {
         Some((length, fresh)) => {
            out.push_str(&fresh);
            length
         },
         None => {
            out.push(letter);
            letter.len_utf8()
         },
      };
      at += length;
      before = text[..at].chars().next_back();
   }
   out
}

impl Shown {
   fn turn(
      &mut self,
      text: &str,
      before: Option<char>,
      wanted: Wanted,
      library: &Library,
   ) -> Option<(usize, String)> {
      let (label, picture, length) = if let Some((label, address)) = labelled(text) {
         let picture = picture(address)?;
         let closing = address[picture.length..].strip_prefix(')')?;
         (Some(label), picture, text.len() - closing.len())
      } else {
         if matches!(before, Some('<' | '(' | '[')) {
            return None;
         }
         let picture = picture(text)?;
         let length = picture.length;
         (None, picture, length)
      };
      let fresh = match picture.kind {
         Kind::Emoji if wanted.emojis => emoji_code(&picture, label, library.emoji(picture.id)),
         Kind::Sticker if wanted.stickers => {
            if self.stickers.iter().all(|sticker| sticker.id != picture.id) {
               let known = library.sticker(picture.id);
               self.stickers.push(sticker_item(&picture, label, known));
            }
            String::new()
         },
         _ => return None,
      };
      self.ids.push(picture.id);
      Some((length, fresh))
   }
}

fn is_numbered_media(host: &str) -> bool {
   ["tenor.com", "giphy.com"]
      .iter()
      .filter_map(|site| {
         host
            .strip_suffix(site)?
            .strip_suffix('.')?
            .strip_prefix("media")
      })
      .any(|number| number.bytes().all(|byte| byte.is_ascii_digit()))
}

fn is_gif(address: &str) -> bool {
   let address = address.to_ascii_lowercase();
   let Some(address) = without_scheme(&address) else {
      return false;
   };
   let address = address.split(['?', '#']).next().unwrap_or_default();
   let Some((host, path)) = address.split_once('/') else {
      return false;
   };
   let page = |start: &str| {
      path
         .strip_prefix(start)
         .is_some_and(|name| !name.is_empty())
   };
   path.ends_with(".gif")
      || match host.strip_prefix("www.").unwrap_or(host) {
         "tenor.com" => page("view/"),
         "giphy.com" | "klipy.com" => page("gifs/"),
         "c.tenor.com" | "i.tenor.com" | "i.giphy.com" | "static.klipy.com" => page(""),
         _ => is_numbered_media(host) && page(""),
      }
}

fn gif_link(text: &str) -> Option<(&str, &str, usize)> {
   let (label, rest) = labelled(text)?;
   let (address, behind) = rest.split_once(')')?;
   let clean =
      !address.contains(|letter: char| letter.is_whitespace() || matches!(letter, '<' | '>'));
   (clean && is_gif(address)).then(|| (label, address, text.len() - behind.len()))
}

fn is_blank(label: &str) -> bool {
   label.chars().all(|letter| {
      letter.is_whitespace() || is_invisible(letter) || matches!(letter, '.' | '_' | '-')
   })
}

fn without_blank_gifs(text: &str) -> String {
   outside_code(text, |part| {
      replaced(part, |rest, _| {
         let (label, _, length) = gif_link(rest)?;
         is_blank(label).then(|| (length, String::new()))
      })
   })
}

fn tidy(text: &str) -> String {
   let narrow = outside_code(text, |part| {
      let mut out = String::with_capacity(part.len());
      let mut gap = None::<(char, usize)>;
      for letter in part.chars().map(Some).chain([None]) {
         if let Some(space) = letter.filter(|letter| matches!(letter, ' ' | '\t')) {
            gap = Some(gap.map_or((space, 1), |(first, count)| (first, count + 1)));
            continue;
         }
         if let Some((first, count)) = gap.take() {
            out.push(if count > 1 { ' ' } else { first });
         }
         out.extend(letter);
      }
      out
   });
   narrow.trim().to_owned()
}

pub fn read(text: &str, wanted: Wanted, library: &Library) -> Option<Shown> {
   if !text.contains("http") && !text.to_ascii_lowercase().contains("http") {
      return None;
   }
   let mut shown = Shown::default();
   let turned = outside_code(text, |part| {
      replaced(part, |rest, before| {
         if !rest.starts_with(['[', 'h', 'H']) {
            return None;
         }
         shown.turn(rest, before, wanted, library)
      })
   });
   let mut cut = !shown.stickers.is_empty();
   let mut fresh = turned;
   if wanted.gifs && fresh.contains("](") {
      let whole = fresh.trim();
      let only_gif = gif_link(whole)
         .filter(|(_, _, length)| *length == whole.len())
         .map(|(_, address, _)| address.to_owned());
      if let Some(address) = only_gif {
         fresh = address;
      } else {
         let left = without_blank_gifs(&fresh);
         cut |= left != fresh;
         fresh = left;
      }
   }
   if cut {
      fresh = tidy(&fresh);
   }
   if fresh == text {
      return None;
   }
   shown.text = fresh;
   Some(shown)
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::library::tests::{
      emoji,
      library,
      sticker,
   };

   const ALL: Wanted = Wanted {
      emojis:   true,
      stickers: true,
      gifs:     true,
   };
   const CAT: &str = "https://cdn.discordapp.com/emojis/123456789012345678.webp";
   const WAVE: &str = "https://media.discordapp.net/stickers/223456789012345678.png";

   fn known() -> Library {
      library(vec![emoji(123_456_789_012_345_678, "cat", 1)], vec![(
         333_456_789_012_345_678,
         sticker("Known", menus::Sticker::APNG),
      )])
   }

   fn shown(text: &str) -> Option<Shown> {
      read(text, ALL, &known())
   }

   fn turned(text: &str) -> String {
      shown(text).map_or_else(|| text.to_owned(), |shown| shown.text)
   }

   #[test]
   fn a_sent_emoji_comes_back_as_an_emoji() {
      let moving = Emoji {
         animated: true,
         ..emoji(123_456_789_012_345_678, "party_1", 1)
      };
      let address = emoji_address(&moving, "48");
      assert_eq!(
         address,
         "https://cdn.discordapp.com/emojis/123456789012345678.gif?size=48&name=party_1&lossless=true"
      );
      let link = named_link("{{NAME}} by me", "party_1", address.clone());
      assert_eq!(
         turned(&format!("hi {link} there")),
         "hi <a:party_1:123456789012345678> there"
      );
      assert_eq!(turned(&address), "<a:party_1:123456789012345678>");
      assert_eq!(named_link("", "party_1", address.clone()), address);
      let hidden = named_link("\u{2800}", "party_1", address);
      assert_eq!(
         turned(&format!("hi {hidden} there")),
         "hi <a:party_1:123456789012345678> there"
      );
   }

   #[test]
   fn the_name_comes_from_the_link_then_from_what_is_known_then_from_the_label() {
      let id = "123456789012345678";
      assert_eq!(turned(CAT), format!("<:cat:{id}>"));
      assert_eq!(
         turned(&format!("{CAT}?NAME=first&name=se%63ond")),
         format!("<:second:{id}>")
      );
      assert_eq!(turned(&format!("{CAT}?name=!")), format!("<:cat:{id}>"));
      let other = CAT.replace(id, "999999999999999999");
      assert_eq!(
         turned(&format!("[:dog face:]({other})")),
         "<:dogface:999999999999999999>"
      );
      assert_eq!(
         turned(&format!("[x]({other})")),
         "<:emoji:999999999999999999>"
      );
   }

   #[test]
   fn moving_emojis_are_told_apart() {
      let id = "123456789012345678";
      assert_eq!(
         turned(&format!("{CAT}?animated=true")),
         format!("<a:cat:{id}>")
      );
      assert_eq!(
         turned(&format!("{CAT}?animated=1#x")),
         format!("<a:cat:{id}>")
      );
      let moving = library(
         vec![Emoji {
            animated: true,
            ..emoji(123_456_789_012_345_678, "cat", 1)
         }],
         Vec::new(),
      );
      let text = |link: &str| read(link, ALL, &moving).unwrap().text;
      assert_eq!(text(CAT), format!("<a:cat:{id}>"));
      assert_eq!(
         text(&format!("{CAT}?animated=false")),
         format!("<:cat:{id}>")
      );
   }

   #[test]
   fn code_and_guarded_links_stay() {
      for text in [
         format!("`{CAT}`"),
         format!("```\n{CAT}\n```"),
         format!("<{CAT}>"),
         "https://cdn.discordapp.com/emojis/12.webp".to_owned(),
         "https://cdn.discordapp.com/emojis/123456789012345678.pngx".to_owned(),
         "https://cdn.discordapp.com.example.com/emojis/123456789012345678.png".to_owned(),
         "no links at all".to_owned(),
      ] {
         assert_eq!(turned(&text), text);
      }
      assert_eq!(
         turned(&format!("`a` {CAT} `{CAT}`")),
         format!("`a` <:cat:123456789012345678> `{CAT}`")
      );
      assert_eq!(
         turned(&format!(
            "HTTPS://CDN.discordapp.com/EMOJIS/123456789012345678.PNG, ok"
         )),
         "<:cat:123456789012345678>, ok"
      );
   }

   #[test]
   fn stickers_leave_the_text_and_come_only_once() {
      let found = shown(&format!(
         "look  at {WAVE}?name=Big+wave%20%F0%9F%91%8B this [x]({WAVE})"
      ))
      .unwrap();
      assert_eq!(found.text, "look at this");
      assert_eq!(found.stickers.len(), 1);
      assert_eq!(found.stickers[0].name, "Big wave \u{1F44B}");
      assert!(found.stickers[0].format == menus::Sticker::PNG);
      let known =
         shown("https://media.discordapp.net/stickers/333456789012345678.png?name=other").unwrap();
      assert_eq!(
         (known.text.as_str(), known.stickers[0].name.as_str()),
         ("", "Known")
      );
      assert!(known.stickers[0].format == menus::Sticker::APNG);
      let broken = shown(&format!("{WAVE}?name=50%&animated=true")).unwrap();
      assert_eq!(broken.stickers[0].name, "50%");
      assert!(broken.stickers[0].format == menus::Sticker::APNG);
      let nameless = shown(&format!("[\u{200B}]({WAVE})")).unwrap();
      assert_eq!(nameless.stickers[0].name, "Sticker");
   }

   #[test]
   fn switches_decide_what_is_turned() {
      let only_gifs = Wanted {
         emojis:   false,
         stickers: false,
         gifs:     true,
      };
      let text = format!("[cat]({CAT}) and {WAVE}");
      assert!(read(&text, only_gifs, &known()).is_none());
      assert!(
         !Wanted {
            gifs: false,
            ..only_gifs
         }
         .anything()
      );
   }

   #[test]
   fn a_message_that_is_only_a_gif_becomes_the_link() {
      assert_eq!(
         turned("[funny](https://tenor.com/view/cat-1)"),
         "https://tenor.com/view/cat-1"
      );
      assert_eq!(
         turned(" [.](https://a.example/x.GIF?b=1) "),
         "https://a.example/x.GIF?b=1"
      );
      assert_eq!(
         turned("[funny](https://tenor.com/view/cat-1) ok"),
         "[funny](https://tenor.com/view/cat-1) ok"
      );
   }

   #[test]
   fn gifs_with_an_empty_name_are_cut_out() {
      let gif = "https://media1.tenor.com/m/abc/cat.webp";
      assert_eq!(turned(&format!("so [\u{2800}]({gif})  true")), "so true");
      assert_eq!(
         turned(&format!("`[.]({gif})` a")),
         format!("`[.]({gif})` a")
      );
      assert_eq!(
         turned("a [.](https://example.com/page) b"),
         "a [.](https://example.com/page) b"
      );
   }

   #[test]
   fn gif_sites_are_known() {
      for address in [
         "https://www.tenor.com/view/x",
         "http://GIPHY.com/gifs/x",
         "https://klipy.com/gifs/x",
         "https://media.tenor.com/x",
         "https://media12.giphy.com/media/x",
         "https://c.tenor.com/x",
         "https://static.klipy.com/x",
         "https://example.com/a/b.gif#x",
      ] {
         assert!(is_gif(address), "{address}");
      }
      for address in [
         "https://tenor.com/search/x",
         "https://mediax.tenor.com/x",
         "https://eviltenor.com/view/x",
         "https://example.com/b.gifv",
         "https://example.com/?a=b.gif",
         "tenor.com/view/x",
      ] {
         assert!(!is_gif(address), "{address}");
      }
   }

   #[test]
   fn names_survive_the_way_through_a_link() {
      for name in ["Big wave", "50% off (now)", "größe+1", "\u{1F44B}"] {
         assert_eq!(
            percent_decoded(&percent_encoded(name)).as_deref(),
            Some(name)
         );
      }
      assert_eq!(percent_encoded("a-_.!~*'b c"), "a-_.!~*'b%20c");
      assert_eq!(percent_decoded("%F0%9F"), None);
      assert_eq!(percent_decoded("%4"), None);
   }
}
