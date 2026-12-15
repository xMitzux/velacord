mod clock;
mod kit;

use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::{
      HashSet,
      VecDeque,
   },
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
      now,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   settings::{
      Kind,
      Spec,
      SwitchSpec,
      Value as SettingValue,
      define,
      get,
   },
   storage,
   types::Place,
   ui::{
      ButtonStyle,
      Choice,
      Component,
      Image,
      Mounted,
      Node,
      Space,
      TextStyle,
      choose,
      open_page,
      toast,
   },
};
use velacord_sdk::Event as GatewayEvent;

const STATS_KEY: &str = "stats";
const COUNT_OTHERS: &str = "countOthers";
const TALLY_LIMIT: usize = 400;
const SHOWN: usize = 15;
const MONTH_DAYS: i64 = 30;
const SEEN_LIMIT: usize = 500;
const SAVE_DELAY_MS: u32 = 15_000;
const EMOJI_SIZE: u32 = 24;

const HOOK_MESSAGE: u32 = 1;
const HOOK_REACTION: u32 = 2;
const HOOK_SAVE: u32 = 3;
const PAGE_ROOT: u32 = 10;
const WIPE: u32 = 11;

const AMBER: u32 = 0xF0_B232;
const VIOLET: u32 = 0x7C_5CF6;
const GREEN: u32 = 0x57_F287;
const BLUE: u32 = 0x5B_8DEF;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct DayCount {
   day:   i64,
   count: u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Tally {
   key:      String,
   name:     String,
   id:       u64,
   animated: bool,
   total:    u64,
   days:     Vec<DayCount>,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Stats {
   since:           u64,
   used_total:      u64,
   reactions_total: u64,
   used:            Vec<Tally>,
   reactions:       Vec<Tally>,
   around:          Vec<Tally>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Board {
   Used,
   Reactions,
   Around,
}

#[derive(Clone)]
struct Emoji {
   key:      String,
   name:     String,
   id:       u64,
   animated: bool,
}

struct Page {
   _mounted: Mounted,
   body:     Node,
   content:  Option<Node>,
}

thread_local! {
   static STATS: RefCell<Option<Stats>> = const { RefCell::new(None) };
   static OTHERS: Flag<bool> = const { Flag::new(false) };
   static SAVING: Flag<bool> = const { Flag::new(false) };
   static SEEN: RefCell<VecDeque<String>> = RefCell::default();
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static HOOKS: RefCell<Vec<Subscription>> = RefCell::default();
}

fn define_settings() {
   define(&[
      Spec {
         key:         COUNT_OTHERS.to_owned(),
         title:       "Also count emojis others use".to_owned(),
         description: Some(
            "Count emojis in messages and reactions from other people in your servers and DMs too. \
             They show up under Popular around you"
               .to_owned(),
         ),
         kind:        Kind::Switch(SwitchSpec {
            default: false,
            holds:   None,
         }),
      },
      Spec {
         key:         "open".to_owned(),
         title:       "Open emoji stats".to_owned(),
         description: Some("See your favorite emojis and reactions.".to_owned()),
         kind:        Kind::Button(None),
      },
      Spec {
         key:         "wipe".to_owned(),
         title:       "Delete all emoji stats".to_owned(),
         description: Some("Start counting from zero. You are asked first.".to_owned()),
         kind:        Kind::Button(None),
      },
   ]);
}

fn load_others() -> bool {
   match get(COUNT_OTHERS) {
      SettingValue::Switch(on) => on,
      _ => false,
   }
}

fn with_stats<R>(work: impl FnOnce(&mut Stats) -> R) -> R {
   STATS.with_borrow_mut(|stats| {
      let stats = stats.get_or_insert_with(|| {
         storage::get(STATS_KEY)
            .and_then(|text| Stats::parse(&text))
            .unwrap_or_default()
      });
      if stats.since == 0 {
         stats.since = now();
      }
      work(stats)
   })
}

fn save_soon() {
   if !SAVING.replace(true) {
      defer(HOOK_SAVE, 0);
   }
}

async fn save_later() {
   sleep(SAVE_DELAY_MS).await;
   SAVING.set(false);
   save_now();
   refresh_page();
}

fn save_now() {
   let json = with_stats(|stats| {
      let today = clock::day(now());
      for list in [&mut stats.used, &mut stats.reactions, &mut stats.around] {
         for tally in list.iter_mut() {
            tally.days.retain(|entry| entry.day > today - MONTH_DAYS);
         }
         sort_by_recent(list, today);
         list.truncate(TALLY_LIMIT);
      }
      stats.to_json()
   });
   if let Err(err) = storage::set(STATS_KEY, &json) {
      write(Level::Warn, &format!("saving emoji stats: {}", err.name()));
      toast("Couldn't save emoji stats");
   }
}

fn recent(tally: &Tally) -> u64 {
   recent_on(tally, clock::day(now()))
}

fn recent_on(tally: &Tally, today: i64) -> u64 {
   tally
      .days
      .iter()
      .filter(|entry| entry.day > today - MONTH_DAYS)
      .map(|entry| entry.count)
      .sum()
}

fn sort_by_recent(list: &mut [Tally], today: i64) {
   list.sort_by_cached_key(|tally| std::cmp::Reverse((recent_on(tally, today), tally.total)));
}

fn first_seen(mark: String) -> bool {
   SEEN.with_borrow_mut(|seen| {
      if seen.contains(&mark) {
         return false;
      }
      seen.push_back(mark);
      while seen.len() > SEEN_LIMIT {
         seen.pop_front();
      }
      true
   })
}

const fn is_regional(code: u32) -> bool {
   matches!(code, 0x1F1E6..=0x1F1FF)
}

const fn is_skin_tone(code: u32) -> bool {
   matches!(code, 0x1F3FB..=0x1F3FF)
}

const fn is_tag(code: u32) -> bool {
   matches!(code, 0xE0020..=0xE007F)
}

const fn is_keycap_base(letter: char) -> bool {
   matches!(letter, '0'..='9' | '#' | '*')
}

const fn emoji_by_default(code: u32) -> bool {
   matches!(
      code,
      0x1F004
         | 0x1F0CF
         | 0x1F170..=0x1F171
         | 0x1F17E..=0x1F17F
         | 0x1F18E
         | 0x1F191..=0x1F19A
         | 0x1F201..=0x1F251
         | 0x1F300..=0x1F3FA
         | 0x1F400..=0x1F64F
         | 0x1F680..=0x1F6FF
         | 0x1F7E0..=0x1F7F0
         | 0x1F90C..=0x1F9FF
         | 0x1FA70..=0x1FAFF
         | 0x231A..=0x231B
         | 0x23E9..=0x23EC
         | 0x23F0
         | 0x23F3
         | 0x25FD..=0x25FE
         | 0x2614..=0x2615
         | 0x2648..=0x2653
         | 0x267F
         | 0x2693
         | 0x26A1
         | 0x26AA..=0x26AB
         | 0x26BD..=0x26BE
         | 0x26C4..=0x26C5
         | 0x26CE
         | 0x26D4
         | 0x26EA
         | 0x26F2..=0x26F3
         | 0x26F5
         | 0x26FA
         | 0x26FD
         | 0x2705
         | 0x270A..=0x270B
         | 0x2728
         | 0x274C
         | 0x274E
         | 0x2753..=0x2755
         | 0x2757
         | 0x2795..=0x2797
         | 0x27B0
         | 0x27BF
         | 0x2B1B..=0x2B1C
         | 0x2B50
         | 0x2B55
         | 0x2764
         | 0x263A
         | 0x2639
         | 0x270C
         | 0x261D
         | 0x2714
         | 0x2716
         | 0x2600..=0x2601
         | 0x2665
         | 0x2763
         | 0x270D
         | 0x2744
         | 0x26A0
         | 0x2620
         | 0x2622..=0x2623
         | 0x262E..=0x262F
         | 0x2640
         | 0x2642
         | 0x267B
         | 0x2702
         | 0x2708..=0x2709
         | 0x270F
         | 0x2733..=0x2734
         | 0x2747
   )
}

const fn emoji_with_selector(code: u32) -> bool {
   matches!(
      code,
      0x00A9 | 0x00AE | 0x203C | 0x2049 | 0x2122 | 0x2139 | 0x2194..=0x2BFF | 0x3030 | 0x303D
         | 0x3297 | 0x3299
   )
}

fn normalized(sequence: &[char]) -> String {
   match sequence {
      [single, '\u{FE0F}'] => single.to_string(),
      _ => sequence.iter().collect(),
   }
}

fn unicode_emojis(text: &str) -> Vec<String> {
   let letters = text.chars().collect::<Vec<_>>();
   let mut found = Vec::new();
   let mut at = 0;
   while at < letters.len() {
      let letter = letters[at];
      let code = u32::from(letter);
      let next = letters.get(at + 1).copied();
      if is_regional(code) {
         if let Some(second) = next.filter(|second| is_regional(u32::from(*second))) {
            found.push([letter, second].iter().collect());
            at += 2;
         } else {
            at += 1;
         }
         continue;
      }
      if is_keycap_base(letter) {
         let after = letters.get(at + 2).copied();
         if next == Some('\u{20E3}') {
            found.push(format!("{letter}\u{FE0F}\u{20E3}"));
            at += 2;
            continue;
         }
         if next == Some('\u{FE0F}') && after == Some('\u{20E3}') {
            found.push(format!("{letter}\u{FE0F}\u{20E3}"));
            at += 3;
            continue;
         }
         at += 1;
         continue;
      }
      let selected = next == Some('\u{FE0F}');
      if !(emoji_by_default(code) || (selected && emoji_with_selector(code))) || next == Some('\u{FE0E}') {
         at += 1;
         continue;
      }
      let mut sequence = vec![letter];
      at += 1;
      loop {
         while let Some(&extra) = letters.get(at) {
            let extra_code = u32::from(extra);
            if extra == '\u{FE0F}' || is_skin_tone(extra_code) || is_tag(extra_code) {
               sequence.push(extra);
               at += 1;
            } else {
               break;
            }
         }
         let joined = letters.get(at) == Some(&'\u{200D}');
         let follower = letters.get(at + 1).copied().filter(|follower| {
            let follower_code = u32::from(*follower);
            emoji_by_default(follower_code) || emoji_with_selector(follower_code)
         });
         match (joined, follower) {
            (true, Some(follower)) => {
               sequence.push('\u{200D}');
               sequence.push(follower);
               at += 2;
            },
            _ => break,
         }
      }
      found.push(normalized(&sequence));
   }
   found
}

fn custom_emojis(text: &str) -> Vec<Emoji> {
   let mut found = Vec::new();
   let mut rest = text;
   while let Some(start) = rest.find('<') {
      rest = &rest[start + 1..];
      let (animated, body) = match rest.strip_prefix("a:") {
         Some(body) => (true, body),
         None => {
            match rest.strip_prefix(':') {
               Some(body) => (false, body),
               None => continue,
            }
         },
      };
      let Some(end) = body.find('>') else {
         break;
      };
      let inside = &body[..end];
      let Some((name, id)) = inside.split_once(':') else {
         continue;
      };
      let name_ok = (2..=32).contains(&name.len())
         && name.chars().all(|letter| letter.is_ascii_alphanumeric() || letter == '_');
      let Some(id) = id.parse::<u64>().ok().filter(|_| name_ok) else {
         continue;
      };
      found.push(Emoji {
         key: format!("c:{id}"),
         name: name.to_owned(),
         id,
         animated,
      });
      rest = &body[end + 1..];
   }
   found
}

fn emojis_in(text: &str) -> Vec<Emoji> {
   let mut all = custom_emojis(text);
   all.extend(unicode_emojis(text).into_iter().map(|glyph| {
      Emoji {
         key:      glyph.clone(),
         name:     glyph,
         id:       0,
         animated: false,
      }
   }));
   all
}

fn reaction_emoji(json: &Value) -> Option<Emoji> {
   let emoji = json.get("emoji")?;
   let name = emoji
      .get("name")
      .and_then(|name| name.text())
      .unwrap_or_default();
   match emoji.get("id").and_then(|id| id.unsigned()) {
      Some(id) => {
         Some(Emoji {
            key: format!("c:{id}"),
            name: if name.is_empty() {
               "emoji".to_owned()
            } else {
               name
            },
            id,
            animated: emoji
               .get("animated")
               .and_then(|flag| flag.boolean())
               .unwrap_or(false),
         })
      },
      None => {
         let letters = name.chars().collect::<Vec<_>>();
         if letters.is_empty() {
            return None;
         }
         let glyph = normalized(&letters);
         Some(Emoji {
            key:      glyph.clone(),
            name:     glyph,
            id:       0,
            animated: false,
         })
      },
   }
}

fn bump(list: &mut Vec<Tally>, emoji: &Emoji, today: i64) {
   let index = match list.iter().position(|tally| tally.key == emoji.key) {
      Some(index) => index,
      None => {
         list.push(Tally {
            key: emoji.key.clone(),
            name: emoji.name.clone(),
            id: emoji.id,
            animated: emoji.animated,
            ..Tally::default()
         });
         list.len() - 1
      },
   };
   let tally = &mut list[index];
   tally.total += 1;
   if emoji.id != 0 {
      tally.name.clone_from(&emoji.name);
      tally.animated = emoji.animated;
   }
   match tally.days.iter_mut().find(|entry| entry.day == today) {
      Some(entry) => entry.count += 1,
      None => {
         tally.days.push(DayCount {
            day:   today,
            count: 1,
         });
      },
   }
   if tally.days.len() > 40 {
      tally.days.retain(|entry| entry.day > today - MONTH_DAYS);
   }
}

fn record(board: Board, emojis: &[Emoji]) {
   if emojis.is_empty() {
      return;
   }
   let today = clock::day(now());
   with_stats(|stats| {
      for emoji in emojis {
         match board {
            Board::Used => {
               stats.used_total += 1;
               bump(&mut stats.used, emoji, today);
            },
            Board::Reactions => {
               stats.reactions_total += 1;
               bump(&mut stats.reactions, emoji, today);
            },
            Board::Around => bump(&mut stats.around, emoji, today),
         }
      }
      for list in [&mut stats.used, &mut stats.reactions, &mut stats.around] {
         if list.len() > TALLY_LIMIT * 2 {
            sort_by_recent(list, today);
            list.truncate(TALLY_LIMIT);
         }
      }
   });
   save_soon();
}

fn on_message(json: &Value) {
   let Some(me) = current_user() else {
      return;
   };
   let Some(author) = json.get("author") else {
      return;
   };
   let Some(author_id) = author.get("id").and_then(|id| id.unsigned()) else {
      return;
   };
   let mine = author_id == me;
   if !mine && (!OTHERS.get() || author.get("bot").and_then(|bot| bot.boolean()) == Some(true)) {
      return;
   }
   let Some(content) = json.get("content").and_then(|content| content.text()) else {
      return;
   };
   if content.is_empty() {
      return;
   }
   let Some(id) = json.get("id").and_then(|id| id.unsigned()) else {
      return;
   };
   if !first_seen(format!("m{id}")) {
      return;
   }
   let emojis = emojis_in(&content);
   record(if mine { Board::Used } else { Board::Around }, &emojis);
}

fn on_reaction(json: &Value) {
   let Some(me) = current_user() else {
      return;
   };
   let Some(user) = json.get("user_id").and_then(|id| id.unsigned()) else {
      return;
   };
   let mine = user == me;
   if !mine && !OTHERS.get() {
      return;
   }
   let Some(emoji) = reaction_emoji(json) else {
      return;
   };
   let message = json
      .get("message_id")
      .and_then(|id| id.unsigned())
      .unwrap_or(0);
   if !first_seen(format!("r{message}:{user}:{}", emoji.key)) {
      return;
   }
   record(
      if mine {
         Board::Reactions
      } else {
         Board::Around
      },
      &[emoji],
   );
}

fn label_of(tally: &Tally) -> String {
   if tally.id == 0 {
      tally.name.clone()
   } else {
      format!(":{}:", tally.name)
   }
}

fn glyph_node(tally: &Tally) -> Option<Node> {
   if tally.id != 0 {
      let ending = if tally.animated { "gif" } else { "png" };
      let image = Node::create(
         0,
         &Component::Image(Image {
            url:    format!(
               "https://cdn.discordapp.com/emojis/{}.{ending}?size=48",
               tally.id
            ),
            width:  EMOJI_SIZE,
            height: EMOJI_SIZE,
         }),
      )
      .ok();
      if image.is_some() {
         return image;
      }
   }
   kit::text(&tally.name, TextStyle::Heading)
}

fn times(count: u64) -> String {
   if count == 1 {
      "1 time".to_owned()
   } else {
      format!("{count} times")
   }
}

fn ranked(list: &[Tally]) -> Vec<Tally> {
   let mut sorted = list.to_vec();
   sort_by_recent(&mut sorted, clock::day(now()));
   sorted.truncate(SHOWN);
   sorted
}

fn board_card(title: &str, accent: u32, list: &[Tally], empty: &str) -> Option<Node> {
   let card = kit::card(Some(title), Some(accent))?;
   let top = ranked(list);
   if top.is_empty() {
      kit::add(&card, kit::text(empty, TextStyle::Muted));
      return Some(card);
   }
   for (place, tally) in (1u32..).zip(&top) {
      let line = kit::row(0, Space::Sm)?;
      kit::add(&line, kit::text(&format!("{place}."), TextStyle::Muted));
      kit::add(&line, glyph_node(tally));
      let words = kit::column(0, Space::Xs)?;
      if tally.id != 0 {
         kit::add(&words, kit::text(&label_of(tally), TextStyle::Label));
      }
      kit::add(
         &words,
         kit::text(
            &format!(
               "{} \u{b7} {} in the last 30 days",
               times(tally.total),
               recent(tally)
            ),
            TextStyle::Muted,
         ),
      );
      line.insert(&words, None);
      card.insert(&line, None);
   }
   Some(card)
}

fn content_node() -> Option<Node> {
   let stats = with_stats(|stats| stats.clone());
   let column = kit::column(0, Space::Md)?;
   let different = stats
      .used
      .iter()
      .chain(&stats.reactions)
      .map(|tally| tally.key.clone())
      .collect::<HashSet<_>>()
      .len();
   let today = clock::day(now());
   let used_month = stats.used.iter().map(|tally| recent_on(tally, today)).sum::<u64>();
   let reactions_month = stats.reactions.iter().map(|tally| recent_on(tally, today)).sum::<u64>();
   let favorite = ranked(&stats.used).into_iter().next();
   let tiles = kit::row(0, Space::Sm)?;
   kit::add(
      &tiles,
      kit::stat(
         "Emojis used",
         &stats.used_total.to_string(),
         Some(&format!("{used_month} in the last 30 days")),
         Some(AMBER),
      ),
   );
   kit::add(
      &tiles,
      kit::stat(
         "Different emojis",
         &different.to_string(),
         Some("in your messages and reactions"),
         Some(VIOLET),
      ),
   );
   kit::add(
      &tiles,
      kit::stat(
         "Favorite",
         &favorite
            .as_ref()
            .map_or_else(|| "\u{2014}".to_owned(), label_of),
         Some(&favorite.as_ref().map_or_else(
            || "not known yet".to_owned(),
            |tally| format!("used {}", times(tally.total)),
         )),
         Some(GREEN),
      ),
   );
   kit::add(
      &tiles,
      kit::stat(
         "Reactions given",
         &stats.reactions_total.to_string(),
         Some(&format!("{reactions_month} in the last 30 days")),
         Some(BLUE),
      ),
   );
   column.insert(&tiles, None);
   kit::add(
      &column,
      kit::text(
         &format!(
            "Counting since {}. Only counts while Discord is open, and only what this device sees.",
            clock::date(stats.since)
         ),
         TextStyle::Muted,
      ),
   );
   kit::add(
      &column,
      board_card(
         "Your top emojis",
         AMBER,
         &stats.used,
         "Nothing counted yet. Send a message with an emoji and it shows up here.",
      ),
   );
   kit::add(
      &column,
      board_card(
         "Top reactions",
         BLUE,
         &stats.reactions,
         "No reactions counted yet. React to a message and it shows up here.",
      ),
   );
   let around_empty = if OTHERS.get() {
      "Nothing counted yet. Emojis from other people show up here as they come in."
   } else {
      "Turn on Also count emojis others use in the plugin settings to fill this in."
   };
   kit::add(
      &column,
      board_card("Popular around you", GREEN, &stats.around, around_empty),
   );
   kit::add(&column, kit::divider());
   kit::add(
      &column,
      kit::button(WIPE, "Delete all emoji stats", ButtonStyle::Danger),
   );
   Some(column)
}

fn refresh_page() {
   PAGE.with_borrow_mut(|page| {
      let Some(page) = page.as_mut() else {
         return;
      };
      let Some(fresh) = content_node() else {
         return;
      };
      if let Some(old) = page.content.take() {
         page.body.remove(&old);
      }
      page.body.insert(&fresh, None);
      page.content = Some(fresh);
   });
}

fn open_stats() {
   PAGE.set(None);
   let opened = (|| {
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      let body = kit::scroll()?;
      root.insert(&body, None);
      let mounted = open_page("Emoji stats", &root).ok()?;
      Some(Page {
         _mounted: mounted,
         body,
         content: None,
      })
   })();
   match opened {
      Some(page) => {
         PAGE.set(Some(page));
         refresh_page();
      },
      None => toast("Couldn't open emoji stats"),
   }
}

async fn wipe_all() {
   let picked = choose(
      Some("Delete all emoji stats?".to_owned()),
      Some("This deletes every emoji and reaction count.".to_owned()),
      vec![
         Choice {
            label:  "Delete".to_owned(),
            icon:   None,
            danger: true,
         },
         Choice {
            label:  "Cancel".to_owned(),
            icon:   None,
            danger: false,
         },
      ],
   )
   .await;
   if picked != Some(0) {
      toast("Nothing was deleted");
      return;
   }
   STATS.set(Some(Stats {
      since: now(),
      ..Stats::default()
   }));
   save_now();
   refresh_page();
   toast("All emoji stats deleted");
}

struct EmojiStats;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Counts the emojis you use in messages and reactions and shows your favorites",
   version: "1.0.2",
   author: "Velacord",
   warning: "Counts your emojis on this PC. It keeps no messages",
)]
impl Plugin for EmojiStats {
   async fn init() -> Result<(), String> {
      define_settings();
      OTHERS.set(load_others());
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![subscribe(
         HOOK_MESSAGE,
         GatewayEvent::MessageCreate.name(),
         all,
      )?];
      match subscribe(HOOK_REACTION, "MESSAGE_REACTION_ADD", all) {
         Ok(subscription) => hooks.push(subscription),
         Err(err) => write(Level::Info, &format!("reactions are not counted: {err:?}")),
      }
      HOOKS.set(hooks);
      Ok(())
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      let json = payload.json();
      match tag {
         HOOK_MESSAGE => on_message(&json),
         HOOK_REACTION => on_reaction(&json),
         _ => {},
      }
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         save_later().await;
      }
   }

   async fn setting_changed(key: String, _value: SettingValue) {
      if key == COUNT_OTHERS {
         let on = load_others();
         OTHERS.set(on);
         refresh_page();
         if on {
            toast("Emojis from other people now count under Popular around you");
         } else {
            toast("Only your own emojis count now");
         }
      }
   }

   async fn setting_pressed(key: String) {
      match key.as_str() {
         "open" => open_stats(),
         "wipe" => wipe_all().await,
         _ => {},
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => PAGE.set(None),
         (WIPE, Event::Press) => wipe_all().await,
         _ => {},
      }
   }
}
