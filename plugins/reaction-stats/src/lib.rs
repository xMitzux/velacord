use velacord_sdk::{
   Hold,
   Spot,
   ToJson as _,
   Tree,
   app,
   build,
   clock,
   commands,
   commands::{
      Call,
      Slash,
   },
   data,
   events,
   events::Heard,
   marks,
   marks::{
      Drawing,
      Marker,
   },
   names,
   options,
   options::OptionRow,
   page,
   past,
   screen,
   store,
   view::{
      ButtonLook,
      Gap,
      Node,
      Touch,
   },
   wording,
};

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
const VIOLET: u32 = 0x7C_5CF6;
const BLUE: u32 = 0x5B_8DEF;
const GOLD: u32 = 0xF6_C453;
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

velacord_sdk::memory! {
   DATA: Option<(u64, Stats)>;
   MINE: Vec<u64>;
   SAVING: Cell<bool>;
   SECTION_MARK: Option<Marker>;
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

fn write_shortly() {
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

fn set_up_settings() {
   options::show(&[OptionRow::button([
      "open",
      "Open reaction stats",
      "See who reacts to your messages most and with which emoji. You can also type /reactionstats",
   ])]);
}

fn emoji_of(emoji: &Tree) -> Option<(String, String)> {
   let name = emoji.text("name").filter(|name| !name.is_empty());
   match emoji.id("id") {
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

async fn who_wrote(json: &Tree, channel: Option<u64>, message: u64) -> Option<u64> {
   if let Some(author) = json.id("message_author_id") {
      return Some(author);
   }
   if let Some(me) = app::me()
      && MINE.with_borrow(|mine| mine.contains(&message))
   {
      return Some(me);
   }
   if let Some(channel) = channel {
      let row = past::first(
         "SELECT json_extract(CAST(v AS TEXT), '$.author.id') FROM messages WHERE k = ? LIMIT 1",
         vec![format!("{channel:020}:{message:020}")],
      )
      .await;
      if let Some(author) = row.number(0) {
         return Some(author);
      }
   }
   past::message(message).await?.at("author")?.id("id")
}

fn name_of_member(json: &Tree) -> Option<String> {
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
      None => names::find_person(reactor).await,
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
   SECTION_MARK.with_borrow(|section| {
      if let Some(section) = section {
         section.refresh(Some(reactor));
      }
   });
   write_shortly();
}

async fn on_reaction(json: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   let Some(message) = json.id("message_id") else {
      return;
   };
   let channel = json.channel();
   let Some(reactor) = json.id("user_id") else {
      return;
   };
   if reactor == me {
      return;
   }
   let Some(emoji) = json.at("emoji").and_then(|emoji| emoji_of(&emoji)) else {
      return;
   };
   if who_wrote(json, channel, message).await != Some(me) {
      return;
   }
   count_reaction(me, reactor, emoji, name_of_member(json)).await;
   refresh_page();
}

async fn on_reactions(json: &Tree) {
   let Some(me) = app::me() else {
      return;
   };
   let Some(message) = json.id("message_id") else {
      return;
   };
   if who_wrote(json, json.channel(), message).await != Some(me) {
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
   let author = json.author();
   if author == Some(me)
      && let Some(id) = json.id("id")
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
   let mut detail = wording::count(person.count, "time", "times");
   if let Some(emoji) = favorite(person) {
      detail.push_str(&format!(", mostly {emoji}"));
   }
   detail.push_str(&format!(", last {}", clock::short_recent(person.last)));
   detail
}

fn summary(stats: &Stats) -> String {
   if stats.total == 0 {
      return "Nobody has reacted to your messages yet.".to_owned();
   }
   format!(
      "{} on your messages from {}.",
      wording::count(stats.total, "reaction", "reactions"),
      wording::count(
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
            wording::or_dash(stats.total),
            Some("on your messages".to_owned()),
            Some(VIOLET),
         ),
         (
            "People",
            wording::or_dash(u64::try_from(stats.people.len()).unwrap_or(0)),
            Some("who reacted".to_owned()),
            Some(BLUE),
         ),
         (
            "Top emoji",
            emojis
               .first()
               .map_or_else(|| "\u{2014}".to_owned(), |emoji| emoji.label.clone()),
            emojis
               .first()
               .map(|emoji| wording::count(emoji.count, "time", "times")),
            Some(GOLD),
         ),
      ]);
      page::plain(&column, &summary(stats));
      page::quiet(
         &column,
         &format!("Counting since {}", clock::short_date(stats.since)),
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
      .map(|emoji| {
         (
            emoji.label.clone(),
            wording::count(emoji.count, "time", "times"),
         )
      })
      .collect::<Vec<_>>();
   page::listing(&column, "Top emoji", None, "No emoji yet.", &top);
   page::actions(&column, &[
      (COPY_TEXT, "Copy it as text", ButtonLook::Second),
      (RESET, "Reset reaction stats", ButtonLook::Danger),
   ]);
   Some(column)
}

fn refresh_page() {
   page::refresh(|| content_node(&current_stats()?));
}

fn open_stats() {
   if app::me().is_none() {
      page::close();
      screen::toast("Reaction stats are not ready yet, try again in a moment");
   } else if page::open("Reaction stats", PAGE_ROOT) {
      refresh_page();
   }
}

fn as_text(stats: &Stats) -> String {
   let mut lines = vec![
      format!(
         "Reaction stats, counting since {}",
         clock::short_date(stats.since)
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
      lines.push(format!(
         "{}: {}",
         emoji.label,
         wording::count(emoji.count, "time", "times")
      ));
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
      screen::toast("All of it is still there");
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
   SECTION_MARK.with_borrow(|section| {
      if let Some(section) = section {
         section.refresh(None);
      }
   });
   refresh_page();
   screen::toast("Reaction stats reset");
}

fn words_of_section(user: u64) -> Option<String> {
   DATA.with_borrow(|data| {
      let (me, stats) = data.as_ref()?;
      if *me == user {
         return None;
      }
      let person = stats
         .people
         .iter()
         .find(|person| person.id == user && person.count > 0)?;
      let mut text = format!(
         "Reacted to your messages {}",
         wording::count(person.count, "time", "times")
      );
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
      set_up_settings();
      if !events::watch([
         (HOOK_REACTION, "MESSAGE_REACTION_ADD"),
         (HOOK_MANY, "MESSAGE_REACTION_ADD_MANY"),
         (HOOK_MINE, "MESSAGE_CREATE"),
      ]) {
         return Err("reactions can't be followed here".to_owned());
      }
      Slash::new(
         "reactionstats",
         "Shows who reacts to your messages most and with which emoji",
      )
      .offer(COMMAND);
      SECTION_MARK.set(
         marks::add_section(SECTION, "Reactions", 61)
            .noted("the profile stays without its section"),
      );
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
         (PAGE_ROOT, Touch::Closed) => page::close(),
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
      let text = words_of_section(id)?;
      Some(Drawing::words(text, None))
   }
}
