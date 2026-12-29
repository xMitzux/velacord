use velacord_sdk::{
   ToJson as _,
   build,
};
mod clock;
mod names;
mod page;

use std::cell::{
   Cell as Flag,
   RefCell,
};

use velacord_sdk::{
   Spot,
   Tree,
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   data,
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
   },
   options::{
      self,
      Control,
      OptionRow,
   },
   past,
   screen,
   store,
   view::{
      ButtonLook,
      Gap,
      Node,
      Touch,
   },
};

use crate::page::Page;

const PEOPLE_LIMIT: usize = 2000;
const EMOJI_LIMIT: usize = 300;
const PERSON_EMOJI_LIMIT: usize = 5;
const PEOPLE_SHOWN: usize = 25;
const EMOJIS_SHOWN: usize = 15;
const SAVE_DELAY_MS: u32 = 5000;
const AUTHOR_MEMORY: usize = 500;

const HOOK_REACTION: u32 = 1;
const HOOK_SAVE: u32 = 2;
const COMMAND: u32 = 3;
const SECTION: u32 = 4;
const HOOK_MINE: u32 = 5;
const HOOK_MANY: u32 = 6;
const PAGE_ROOT: u32 = 10;
const COPY_TEXT: u32 = 11;
const RESET: u32 = 12;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct EmojiCount {
   #[json(name = "k", usual)]
   key:   String,
   #[json(name = "n", usual)]
   label: String,
   #[json(name = "c", usual)]
   count: u64,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Person {
   #[json(name = "i", usual)]
   id:     u64,
   #[json(name = "n", usual)]
   name:   String,
   #[json(name = "c", usual)]
   count:  u64,
   #[json(name = "l", usual)]
   last:   u64,
   #[json(name = "e", usual)]
   emojis: Vec<EmojiCount>,
}

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Stats {
   #[json(usual)]
   since:  u64,
   #[json(usual)]
   total:  u64,
   #[json(usual)]
   people: Vec<Person>,
   #[json(usual)]
   emojis: Vec<EmojiCount>,
}

struct Held {
   _hooks:   Vec<Listener>,
   _command: Option<Command>,
   section:  Option<Marker>,
}

thread_local! {
   static DATA: RefCell<Option<(u64, Stats)>> = const { RefCell::new(None) };
   static MINE: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
   static SAVING: Flag<bool> = const { Flag::new(false) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
}

fn storage_key(me: u64) -> String {
   format!("stats-{me}")
}

fn load_stats(me: u64) -> Stats {
   store::load::<Stats>(&storage_key(me))
      .filter(|stats| stats.since > 0)
      .unwrap_or_else(|| {
         Stats {
            since: app::clock(),
            ..Stats::default()
         }
      })
}

fn with_stats<R>(me: u64, work: impl FnOnce(&mut Stats) -> R) -> R {
   let switched = DATA.with_borrow(|data| data.as_ref().is_some_and(|(owner, _)| *owner != me));
   if switched {
      save_now();
   }
   DATA.with_borrow_mut(|data| {
      if data.as_ref().is_none_or(|(owner, _)| *owner != me) {
         *data = Some((me, load_stats(me)));
      }
      let (_, stats) = data.as_mut().expect("loaded above");
      work(stats)
   })
}

fn current_stats() -> Option<Stats> {
   let me = app::me()?;
   Some(with_stats(me, |stats| stats.clone()))
}

fn by_count<T>(list: &mut [T], count: impl Fn(&T) -> u64) {
   list.sort_by_key(|item| std::cmp::Reverse(count(item)));
}

fn save_soon() {
   if !SAVING.replace(true) {
      app::later(HOOK_SAVE, 0);
   }
}

fn save_now() {
   let Some((me, json)) = DATA.with_borrow_mut(|data| {
      let (me, stats) = data.as_mut()?;
      stats.people.sort_by(|left, right| {
         right
            .count
            .cmp(&left.count)
            .then(right.last.cmp(&left.last))
      });
      stats.people.truncate(PEOPLE_LIMIT);
      by_count(&mut stats.emojis, |emoji| emoji.count);
      stats.emojis.truncate(EMOJI_LIMIT);
      Some((*me, stats.to_json()))
   }) else {
      return;
   };
   if let Err(err) = store::write(&storage_key(me), &json) {
      app::warn(&format!("reaction-stats: saving failed: {}", err.name()));
      screen::toast("Couldn't save reaction stats");
   }
}

fn define_settings() {
   options::show(&[OptionRow {
      key:         "open".to_owned(),
      title:       "Open reaction stats".to_owned(),
      about: Some(
         "See who reacts to your messages most and with which emoji. You can also type /reactionstats"
            .to_owned(),
      ),
      control:        Control::Button(None),
   }]);
}

fn id_of(value: Option<Tree>) -> Option<u64> {
   value?.as_id()
}

fn emoji_of(emoji: &Tree) -> Option<(String, String)> {
   let name = emoji.text("name").filter(|name| !name.is_empty());
   match id_of(emoji.at("id")) {
      Some(id) => {
         let name = name.unwrap_or_else(|| "emoji".to_owned());
         Some((format!("{name}:{id}"), format!(":{name}:")))
      },
      None => name.map(|name| (name.clone(), name)),
   }
}

fn remember_mine(id: u64) {
   MINE.with_borrow_mut(|mine| {
      mine.push(id);
      if mine.len() > AUTHOR_MEMORY {
         let extra = mine.len() - AUTHOR_MEMORY;
         mine.drain(..extra);
      }
   });
}

async fn author_of(json: &Tree, channel: Option<u64>, message: u64) -> Option<u64> {
   if let Some(author) = id_of(json.at("message_author_id")) {
      return Some(author);
   }
   if let Some(me) = app::me()
      && MINE.with_borrow(|mine| mine.contains(&message))
   {
      return Some(me);
   }
   if let Some(channel) = channel {
      let row = names::first_row(
         "SELECT json_extract(CAST(v AS TEXT), '$.author.id') FROM messages WHERE k = ? LIMIT 1",
         vec![format!("{channel:020}:{message:020}")],
      )
      .await;
      if let Some(author) = names::cell_text(row.first()).and_then(|id| id.parse().ok()) {
         return Some(author);
      }
   }
   past::message(message).await?.at("author")?.id("id")
}

fn member_name(json: &Tree) -> Option<String> {
   let member = json
      .at("member")
      .filter(|member| member.sort() == data::Kind::Object)?;
   let user = member
      .at("user")
      .filter(|user| user.sort() == data::Kind::Object)?;
   ["global_name", "username"].into_iter().find_map(|key| {
      user
         .field(key)
         .and_then(|name| name.as_text())
         .filter(|name| !name.trim().is_empty())
   })
}

fn bump_emoji(list: &mut Vec<EmojiCount>, key: &str, label: &str, limit: usize) {
   match list.iter_mut().find(|emoji| emoji.key == key) {
      Some(emoji) => emoji.count += 1,
      None => {
         if list.len() >= limit {
            by_count(list, |emoji| emoji.count);
            list.truncate(limit.saturating_sub(1));
         }
         list.push(EmojiCount {
            key:   key.to_owned(),
            label: label.to_owned(),
            count: 1,
         });
      },
   }
}

async fn count_reaction(me: u64, reactor: u64, emoji: (String, String), name_hint: Option<String>) {
   let known = with_stats(me, |stats| {
      stats.people.iter().any(|person| person.id == reactor)
   });
   let name = match name_hint {
      Some(name) => Some(name),
      None if known => None,
      None => names::user_name(reactor).await,
   };
   let at = app::clock();
   with_stats(me, |stats| {
      stats.total += 1;
      bump_emoji(&mut stats.emojis, &emoji.0, &emoji.1, EMOJI_LIMIT * 2);
      match stats.people.iter_mut().find(|person| person.id == reactor) {
         Some(person) => {
            person.count += 1;
            person.last = at;
            if let Some(name) = name {
               person.name = name;
            }
            bump_emoji(
               &mut person.emojis,
               &emoji.0,
               &emoji.1,
               PERSON_EMOJI_LIMIT * 2,
            );
         },
         None => {
            if stats.people.len() >= PEOPLE_LIMIT * 2 {
               stats.people.sort_by(|left, right| {
                  right
                     .count
                     .cmp(&left.count)
                     .then(right.last.cmp(&left.last))
               });
               stats.people.truncate(PEOPLE_LIMIT);
            }
            stats.people.push(Person {
               id:     reactor,
               name:   name.unwrap_or_else(|| "Unknown user".to_owned()),
               count:  1,
               last:   at,
               emojis: vec![EmojiCount {
                  key:   emoji.0.clone(),
                  label: emoji.1.clone(),
                  count: 1,
               }],
            });
         },
      }
   });
   HELD.with_borrow(|held| {
      if let Some(section) = held.as_ref().and_then(|held| held.section.as_ref()) {
         section.refresh(Some(reactor));
      }
   });
   save_soon();
}

async fn on_reaction(json: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   let Some(message) = id_of(json.at("message_id")) else {
      return;
   };
   let channel = id_of(json.at("channel_id"));
   let Some(reactor) = id_of(json.at("user_id")) else {
      return;
   };
   if reactor == me {
      return;
   }
   let Some(emoji) = json.at("emoji").and_then(|emoji| emoji_of(&emoji)) else {
      return;
   };
   if author_of(json, channel, message).await != Some(me) {
      return;
   }
   count_reaction(me, reactor, emoji, member_name(json)).await;
   refresh_page();
}

async fn on_reactions(json: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   let Some(message) = id_of(json.at("message_id")) else {
      return;
   };
   if author_of(json, id_of(json.at("channel_id")), message).await != Some(me) {
      return;
   }
   for reaction in json.list("reactions") {
      let Some(emoji) = reaction.at("emoji").and_then(|emoji| emoji_of(&emoji)) else {
         continue;
      };
      for reactor in reaction.list("users") {
         if let Some(reactor) = reactor.as_id().filter(|reactor| *reactor != me) {
            count_reaction(me, reactor, emoji.clone(), None).await;
         }
      }
   }
   refresh_page();
}

fn on_my_message(json: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   let author = json.at("author").and_then(|author| id_of(author.at("id")));
   if author == Some(me)
      && let Some(id) = id_of(json.at("id"))
   {
      remember_mine(id);
   }
}

fn ranked_people(stats: &Stats) -> Vec<Person> {
   let mut people = stats.people.clone();
   people.sort_by(|left, right| {
      right
         .count
         .cmp(&left.count)
         .then(right.last.cmp(&left.last))
   });
   people
}

fn ranked_emojis(list: &[EmojiCount]) -> Vec<EmojiCount> {
   let mut emojis = list.to_vec();
   by_count(&mut emojis, |emoji| emoji.count);
   emojis
}

fn favorite(person: &Person) -> Option<String> {
   ranked_emojis(&person.emojis)
      .first()
      .map(|emoji| emoji.label.clone())
}

fn person_detail(person: &Person) -> String {
   let mut detail = page::times(person.count);
   if let Some(emoji) = favorite(person) {
      detail.push_str(&format!(", mostly {emoji}"));
   }
   detail.push_str(&format!(", last {}", clock::stamp(person.last)));
   detail
}

fn summary(stats: &Stats) -> String {
   if stats.total == 0 {
      return "Nobody has reacted to your messages yet.".to_owned();
   }
   format!(
      "{} on your messages from {}.",
      page::plural(stats.total, "reaction", "reactions"),
      page::plural(
         u64::try_from(stats.people.len()).unwrap_or(0),
         "person",
         "people"
      )
   )
}

fn content_node(stats: &Stats) -> Option<Node> {
   let column = build::column(0, Gap::Medium)?;
   let emojis = ranked_emojis(&stats.emojis);
   {
      page::tiles(&column, &[
         (
            "Reactions",
            page::count_or_dash(stats.total),
            Some("on your messages".to_owned()),
            Some(page::VIOLET),
         ),
         (
            "People",
            page::count_or_dash(u64::try_from(stats.people.len()).unwrap_or(0)),
            Some("who reacted".to_owned()),
            Some(page::BLUE),
         ),
         (
            "Top emoji",
            emojis
               .first()
               .map_or_else(|| "\u{2014}".to_owned(), |emoji| emoji.label.clone()),
            emojis.first().map(|emoji| page::times(emoji.count)),
            Some(page::GOLD),
         ),
      ]);
      page::body(&column, &summary(stats));
      page::muted(
         &column,
         &format!("Counting since {}", clock::date(stats.since)),
      );
   }
   let people = ranked_people(stats)
      .iter()
      .take(PEOPLE_SHOWN)
      .map(|person| (person.name.clone(), person_detail(person)))
      .collect::<Vec<_>>();
   page::listing(
      &column,
      "Who reacts most",
      None,
      "No reactions yet. This fills in when people react to messages you sent.",
      &people,
   );
   let top = emojis
      .iter()
      .take(EMOJIS_SHOWN)
      .map(|emoji| (emoji.label.clone(), page::times(emoji.count)))
      .collect::<Vec<_>>();
   page::listing(&column, "Top emoji", None, "No emoji yet.", &top);
   page::actions(&column, &[
      (COPY_TEXT, "Copy as text", ButtonLook::Second),
      (RESET, "Reset reaction stats", ButtonLook::Danger),
   ]);
   Some(column)
}

fn refresh_page() {
   if PAGE.with_borrow(Option::is_none) {
      return;
   }
   let Some(stats) = current_stats() else {
      return;
   };
   let Some(fresh) = content_node(&stats) else {
      return;
   };
   PAGE.with_borrow_mut(|page| {
      if let Some(page) = page.as_mut() {
         page.fill(fresh);
      }
   });
}

fn open_stats() {
   PAGE.set(None);
   if app::me().is_none() {
      screen::toast("Reaction stats are not ready yet, try again in a moment");
      return;
   }
   match Page::open("Reaction stats", PAGE_ROOT) {
      Some(page) => {
         PAGE.set(Some(page));
         refresh_page();
      },
      None => screen::toast("Couldn't open reaction stats"),
   }
}

fn as_text(stats: &Stats) -> String {
   let mut lines = vec![
      format!(
         "Reaction stats, counting since {}",
         clock::date(stats.since)
      ),
      summary(stats),
      String::new(),
      "Who reacts most:".to_owned(),
   ];
   for person in ranked_people(stats).iter().take(PEOPLE_SHOWN) {
      lines.push(format!("{}: {}", person.name, person_detail(person)));
   }
   lines.push(String::new());
   lines.push("Top emoji:".to_owned());
   for emoji in ranked_emojis(&stats.emojis).iter().take(EMOJIS_SHOWN) {
      lines.push(format!("{}: {}", emoji.label, page::times(emoji.count)));
   }
   lines.join("\n")
}

async fn reset() {
   if !page::confirm(
      "Reset reaction stats?",
      "This deletes every count and starts counting again from now.",
      "Reset",
   )
   .await
   {
      screen::toast("Nothing was deleted");
      return;
   }
   let Some(me) = app::me() else {
      return;
   };
   with_stats(me, |stats| {
      *stats = Stats {
         since: app::clock(),
         ..Stats::default()
      };
   });
   save_now();
   HELD.with_borrow(|held| {
      if let Some(section) = held.as_ref().and_then(|held| held.section.as_ref()) {
         section.refresh(None);
      }
   });
   refresh_page();
   screen::toast("Reaction stats reset");
}

fn section_text(user: u64) -> Option<String> {
   DATA.with_borrow(|data| {
      let (me, stats) = data.as_ref()?;
      if *me == user {
         return None;
      }
      let person = stats
         .people
         .iter()
         .find(|person| person.id == user && person.count > 0)?;
      let mut text = format!("Reacted to your messages {}", page::times(person.count));
      if let Some(emoji) = favorite(person) {
         text.push_str(&format!(", mostly with {emoji}"));
      }
      Some(text)
   })
}

struct ReactionStats;

#[velacord_sdk::plugin(
   description: "Counts who reacts to your messages and with which emoji, with a stats page, a /reactionstats command and a line on their profile",
   version: "1.1.4",
   author: "Velacord",
   warning: "Saves who reacted to your messages and with which emoji on this PC",
   enabled: false,
)]
impl Plugin for ReactionStats {
   async fn start() -> Result<(), String> {
      define_settings();
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for (tag, event) in [
         (HOOK_REACTION, "MESSAGE_REACTION_ADD"),
         (HOOK_MANY, "MESSAGE_REACTION_ADD_MANY"),
         (HOOK_MINE, "MESSAGE_CREATE"),
      ] {
         match events::listen(tag, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => app::note(&format!("reaction-stats: no {event}: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("no reaction events in this build".to_owned());
      }
      let command = commands::add(
         COMMAND,
         "reactionstats",
         "Shows who reacts to your messages most and with which emoji",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("reaction-stats: no /reactionstats: {err:?}")))
      .ok();
      let section = marks::add_section(SECTION, "Reactions", 61)
         .inspect_err(|err| {
            app::note(&format!(
               "reaction-stats: no profile section: {}",
               err.name()
            ))
         })
         .ok();
      HELD.set(Some(Held {
         _hooks: hooks,
         _command: command,
         section,
      }));
      if let Some(me) = app::me() {
         with_stats(me, |_| ());
      }
      Ok(())
   }

   async fn heard(tag: u32, payload: &Heard) {
      let json = payload;
      match tag {
         HOOK_MINE => on_my_message(&json),
         HOOK_MANY => on_reactions(&json).await,
         _ => on_reaction(&json).await,
      }
   }

   async fn later(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         app::sleep(SAVE_DELAY_MS).await;
         SAVING.set(false);
         save_now();
      }
   }

   async fn pressed(key: String) {
      if key == "open" {
         open_stats();
      }
   }

   async fn changed(_key: String, _value: options::Value) {}

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open_stats();
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => PAGE.set(None),
         (COPY_TEXT, Touch::Pressed) => {
            if let Some(stats) = current_stats() {
               screen::copy(&as_text(&stats));
               screen::toast("Copied reaction stats");
            }
         },
         (RESET, Touch::Pressed) => reset().await,
         _ => {},
      }
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      let text = section_text(id)?;
      Some(Drawing {
         pieces: vec![Piece {
            text,
            color: None,
            symbols: Vec::new(),
         }],
         wash:   None,
      })
   }
}
