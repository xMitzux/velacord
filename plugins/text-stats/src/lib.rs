use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   app,
   build,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
   },
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

const ROOT: u32 = 1;
const COPY_SUMMARY: u32 = 2;
const READING_WORDS_PER_MINUTE: usize = 230;
const SPEAKING_WORDS_PER_MINUTE: usize = 150;
const TOP_WORDS: usize = 5;
const SHORTEST_TOP_WORD: usize = 4;

const LANGUAGES: [(&str, &[&str]); 12] = [
   ("English", &[
      "the", "and", "is", "are", "you", "that", "this", "with", "have", "for", "not", "was",
      "what", "it's", "don't", "just",
   ]),
   ("German", &[
      "der", "die", "das", "und", "ist", "nicht", "ich", "du", "ein", "eine", "mit", "auch", "wir",
      "sie", "aber", "noch", "schon", "bin", "hab",
   ]),
   ("French", &[
      "le", "la", "les", "et", "est", "je", "tu", "pas", "une", "des", "que", "qui", "c'est",
      "pour", "avec", "mais", "très",
   ]),
   ("Spanish", &[
      "el", "los", "las", "y", "es", "que", "pero", "una", "por", "para", "con", "muy", "está",
      "yo", "tú", "como", "qué",
   ]),
   ("Italian", &[
      "il", "gli", "e", "è", "che", "non", "per", "una", "sono", "con", "ma", "anche", "io",
      "questo", "della", "perché",
   ]),
   ("Portuguese", &[
      "o", "os", "as", "e", "é", "que", "não", "uma", "com", "para", "mas", "você", "isso",
      "muito", "também", "eu",
   ]),
   ("Dutch", &[
      "de", "het", "een", "en", "is", "niet", "ik", "je", "dat", "met", "maar", "ook", "wat",
      "zijn", "voor", "heb",
   ]),
   ("Polish", &[
      "i", "nie", "jest", "to", "się", "że", "na", "co", "jak", "ale", "mam", "tak", "już", "czy",
      "jestem",
   ]),
   ("Turkish", &[
      "ve", "bir", "bu", "da", "de", "ne", "için", "çok", "ben", "sen", "değil", "var", "yok",
      "ama", "gibi",
   ]),
   ("Swedish", &[
      "och", "är", "att", "det", "som", "inte", "jag", "du", "en", "på", "med", "har", "för",
      "men", "också",
   ]),
   ("Danish or Norwegian", &[
      "og", "er", "ikke", "det", "jeg", "du", "en", "på", "med", "har", "som", "men", "også", "til",
   ]),
   ("Indonesian", &[
      "dan", "yang", "di", "ini", "itu", "tidak", "aku", "kamu", "ada", "dengan", "untuk", "juga",
      "saya", "apa",
   ]),
];

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

struct Shown {
   _mounted: screen::Shown,
   _nodes:   Vec<Node>,
   summary:  String,
}

struct Numbers {
   characters:    usize,
   without_space: usize,
   words:         usize,
   sentences:     usize,
   lines:         usize,
   links:         usize,
   mentions:      usize,
   emojis:        usize,
   numbers:       usize,
   capitals:      usize,
   letters:       usize,
   language:      String,
   top:           Vec<(String, usize)>,
}

fn is_emoji(letter: char) -> bool {
   matches!(u32::from(letter), 0x1F300..=0x1FAFF | 0x2600..=0x27BF | 0x1F000..=0x1F2FF)
}

fn count_custom_emojis(text: &str) -> usize {
   let mut count = 0;
   let mut rest = text;
   while let Some(start) = rest.find('<') {
      let after = &rest[start + 1..];
      let Some(end) = after.find('>') else {
         break;
      };
      let inner = &after[..end];
      let inner = inner.strip_prefix('a').unwrap_or(inner);
      if let Some(body) = inner.strip_prefix(':')
         && let Some((name, id)) = body.rsplit_once(':')
         && !name.is_empty()
         && !id.is_empty()
         && id.chars().all(|digit| digit.is_ascii_digit())
      {
         count += 1;
      }
      rest = &after[end..];
   }
   count
}

fn count_mentions(text: &str) -> usize {
   ["<@", "<#"]
      .iter()
      .map(|start| text.matches(start).count())
      .sum()
}

fn script_language(text: &str) -> Option<&'static str> {
   let mut counts: HashMap<&'static str, usize> = HashMap::new();
   let mut letters = 0usize;
   for letter in text.chars().filter(|letter| letter.is_alphabetic()) {
      letters += 1;
      let script = match u32::from(letter) {
         0x0400..=0x04FF => "Cyrillic script (Russian, Ukrainian or similar)",
         0x0370..=0x03FF => "Greek",
         0x0590..=0x05FF => "Hebrew",
         0x0600..=0x06FF => "Arabic script (Arabic, Persian or similar)",
         0x0900..=0x097F => "Devanagari script (Hindi or similar)",
         0x0E00..=0x0E7F => "Thai",
         0x3040..=0x30FF => "Japanese",
         0xAC00..=0xD7AF | 0x1100..=0x11FF => "Korean",
         0x4E00..=0x9FFF => "Chinese characters",
         _ => continue,
      };
      *counts.entry(script).or_default() += 1;
   }
   if counts.contains_key("Japanese") {
      return Some("Japanese");
   }
   let (script, found) = counts.into_iter().max_by_key(|(_, found)| *found)?;
   (found * 3 >= letters).then_some(script)
}

fn guess_language(words: &[String]) -> String {
   let mut best: Option<(&str, usize)> = None;
   let mut second = 0;
   for (language, common) in LANGUAGES {
      let hits = words
         .iter()
         .filter(|word| common.contains(&word.as_str()))
         .count();
      match best {
         Some((_, top)) if hits <= top => second = second.max(hits),
         _ => {
            second = best.map_or(0, |(_, top)| top);
            best = Some((language, hits));
         },
      }
   }
   match best {
      Some((language, hits)) if hits >= 2 && hits > second => language.to_owned(),
      _ => "Not sure".to_owned(),
   }
}

fn measure(text: &str) -> Numbers {
   let characters = text.chars().count();
   let without_space = text
      .chars()
      .filter(|letter| !letter.is_whitespace())
      .count();
   let tokens: Vec<&str> = text.split_whitespace().collect();
   let words: Vec<String> = tokens
      .iter()
      .filter(|token| !token.starts_with('<') && !token.starts_with("http"))
      .map(|token| {
         token
            .trim_matches(|letter: char| !letter.is_alphanumeric() && letter != '\'')
            .to_lowercase()
      })
      .filter(|word| word.chars().any(char::is_alphanumeric))
      .collect();
   let plain = tokens
      .iter()
      .filter(|token| !token.starts_with('<') && !token.starts_with("http"))
      .flat_map(|token| token.chars().chain(Some(' ')))
      .collect::<String>();
   let mut sentences = 0;
   let mut in_end = false;
   let mut letters = plain.chars().peekable();
   while let Some(letter) = letters.next() {
      let inside = letter == '.' && letters.peek().is_some_and(|next| next.is_alphanumeric());
      if !inside && matches!(letter, '.' | '!' | '?' | '。' | '！' | '？') {
         if !in_end {
            sentences += 1;
         }
         in_end = true;
      } else if !letter.is_whitespace() {
         in_end = false;
      }
   }
   if !in_end && !words.is_empty() {
      sentences += 1;
   }
   let lines = text.lines().filter(|line| !line.trim().is_empty()).count();
   let links = tokens
      .iter()
      .filter(|token| token.contains("http://") || token.contains("https://"))
      .count();
   let emojis = text.chars().filter(|letter| is_emoji(*letter)).count() + count_custom_emojis(text);
   let numbers = words
      .iter()
      .filter(|word| {
         word
            .chars()
            .all(|letter| letter.is_ascii_digit() || letter == '.' || letter == ',')
      })
      .count();
   let letters = text.chars().filter(|letter| letter.is_alphabetic()).count();
   let capitals = text.chars().filter(|letter| letter.is_uppercase()).count();
   let common = LANGUAGES
      .iter()
      .flat_map(|(_, common)| common.iter())
      .collect::<Vec<_>>();
   let mut tally: HashMap<&str, usize> = HashMap::new();
   for word in &words {
      if word.chars().count() >= SHORTEST_TOP_WORD
         && !common.iter().any(|known| **known == word.as_str())
      {
         *tally.entry(word.as_str()).or_default() += 1;
      }
   }
   let mut top: Vec<(String, usize)> = tally
      .into_iter()
      .filter(|(_, count)| *count >= 2)
      .map(|(word, count)| (word.to_owned(), count))
      .collect();
   top.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
   top.truncate(TOP_WORDS);
   let language = script_language(text).map_or_else(|| guess_language(&words), str::to_owned);
   Numbers {
      characters,
      without_space,
      words: words.len(),
      sentences,
      lines,
      links,
      mentions: count_mentions(text),
      emojis,
      numbers,
      capitals,
      letters,
      language,
      top,
   }
}

fn duration(words: usize, per_minute: usize) -> String {
   let seconds = (words * 60).div_ceil(per_minute.max(1));
   match seconds {
      0 => "None".to_owned(),
      1..=59 => format!("{seconds} s"),
      _ => format!("{} min {} s", seconds / 60, seconds % 60),
   }
}

fn shouting(numbers: &Numbers) -> Option<String> {
   (numbers.letters >= 12)
      .then(|| numbers.capitals * 100 / numbers.letters)
      .filter(|share| *share >= 60)
      .map(|share| format!("{share}% of the letters are capitals"))
}

fn summary(numbers: &Numbers) -> String {
   let mut lines = vec![
      format!(
         "Characters: {} ({} without spaces)",
         numbers.characters, numbers.without_space
      ),
      format!("Words: {}", numbers.words),
      format!("Sentences: {}", numbers.sentences),
      format!("Lines: {}", numbers.lines),
      format!(
         "Reading time: {}",
         duration(numbers.words, READING_WORDS_PER_MINUTE)
      ),
      format!(
         "Speaking time: {}",
         duration(numbers.words, SPEAKING_WORDS_PER_MINUTE)
      ),
      format!("Language: {}", numbers.language),
      format!(
         "Links: {}, mentions: {}, emojis: {}, numbers: {}",
         numbers.links, numbers.mentions, numbers.emojis, numbers.numbers
      ),
   ];
   if !numbers.top.is_empty() {
      let top = numbers
         .top
         .iter()
         .map(|(word, count)| format!("{word} ({count})"))
         .collect::<Vec<_>>()
         .join(", ");
      lines.push(format!("Most used words: {top}"));
   }
   lines.join("\n")
}

fn stat_row(nodes: &mut Vec<Node>, parent: &Node, stats: &[(&str, String, Option<&str>)]) {
   let Some(row) = build::row(0, Gap::Medium) else {
      return;
   };
   for (label, value, hint) in stats {
      build::add(&row, build::stat(label, value, *hint, None));
   }
   parent.put(&row, None);
   nodes.push(row);
}

fn show(numbers: &Numbers) -> Option<Shown> {
   let root = build::column(ROOT, Gap::Medium)?;
   let mut nodes = Vec::new();
   stat_row(&mut nodes, &root, &[
      (
         "Characters",
         numbers.characters.to_string(),
         Some(&format!("{} without spaces", numbers.without_space)),
      ),
      ("Words", numbers.words.to_string(), None),
      ("Sentences", numbers.sentences.to_string(), None),
      ("Lines", numbers.lines.to_string(), None),
   ]);
   stat_row(&mut nodes, &root, &[
      (
         "Reading time",
         duration(numbers.words, READING_WORDS_PER_MINUTE),
         Some("at 230 words a minute"),
      ),
      (
         "Speaking time",
         duration(numbers.words, SPEAKING_WORDS_PER_MINUTE),
         Some("read out loud"),
      ),
      (
         "Language",
         numbers.language.clone(),
         Some("a guess from common words"),
      ),
   ]);
   if let Some(card) = build::card(Some("Contains"), None) {
      build::add(
         &card,
         build::text(
            &format!(
               "{} links, {} mentions, {} emojis, {} numbers",
               numbers.links, numbers.mentions, numbers.emojis, numbers.numbers
            ),
            Lettering::Normal,
         ),
      );
      if let Some(shout) = shouting(numbers) {
         build::add(&card, build::text(&shout, Lettering::Quiet));
      }
      root.put(&card, None);
      nodes.push(card);
   }
   if !numbers.top.is_empty()
      && let Some(card) = build::card(Some("Most used words"), None)
   {
      for (word, count) in &numbers.top {
         build::add(
            &card,
            build::text(&format!("{word}: {count} times"), Lettering::Normal),
         );
      }
      root.put(&card, None);
      nodes.push(card);
   }
   let footer = build::row(0, Gap::Small)?;
   build::add(
      &footer,
      build::button(COPY_SUMMARY, "Copy summary", ButtonLook::Second),
   );
   let mounted = screen::open_dialog(
      &Dialog {
         title:    "Text statistics".to_owned(),
         subtitle: None,
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )
   .inspect_err(|err| app::warn(&format!("text-stats: dialog: {}", err.name())))
   .ok()?;
   nodes.push(root);
   nodes.push(footer);
   Some(Shown {
      _mounted: mounted,
      _nodes:   nodes,
      summary:  summary(numbers),
   })
}

struct TextStats;

#[velacord_sdk::plugin(
   description: "Counts the characters, words and sentences of a message and shows its reading time and likely language, from the message menu",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for TextStats {
   async fn start() -> Result<(), String> {
      let action = menus::add(0u32, Menu::Message, &Row {
         face:       Choice {
            label:  "Text statistics".to_owned(),
            icon:   Some(Icon::Named("CircleInformation".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      message
         .content()
         .is_some_and(|text| !text.trim().is_empty())
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let Some(text) = message.content().filter(|text| !text.trim().is_empty()) else {
         screen::toast("This message has no text to count");
         return;
      };
      let numbers = measure(&text);
      SHOWN.set(None);
      match show(&numbers) {
         Some(shown) => SHOWN.set(Some(shown)),
         None => {
            screen::copy(&summary(&numbers));
            screen::toast("Couldn't open the window, so the statistics were copied");
         },
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (COPY_SUMMARY, Touch::Pressed) => {
            let text = SHOWN.with_borrow(|shown| shown.as_ref().map(|shown| shown.summary.clone()));
            if let Some(text) = text {
               screen::copy(&text);
               screen::toast("Statistics copied");
            }
         },
         (ROOT, Touch::Closed) => SHOWN.set(None),
         _ => {},
      }
   }
}
