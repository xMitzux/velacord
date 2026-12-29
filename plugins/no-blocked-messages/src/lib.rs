mod history;
mod people;

use std::{
   cell::RefCell,
   collections::{
      BTreeMap,
      BTreeSet,
      VecDeque,
   },
};

use velacord_sdk::{
   Tree,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   past::{
      self,
      Cell,
   },
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
   },
   store,
};

use crate::people::People;

const SAVED: &str = "relationships";
const LIST: &str = "/users/@me/relationships";

const SETTLE_MS: u32 = 3_000;
const CLEANING_ROUNDS: u32 = 5;
const MOST_AT_ONCE: usize = 100;
const MOST_NOTED: usize = 4_000;
const FIRST_RETRY_MS: u32 = 5_000;
const LONGEST_RETRY_MS: u32 = 300_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Message,
   Ready,
   Changed,
   Removed,
   History,
   Clean,
   Refresh,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "applyToIgnored",
      title = "Also hide ignored users",
      about = "Messages from people you set to Ignore disappear too, just like from people you blocked",
      usual = true
   )]
   apply_to_ignored: bool,
}

struct Note {
   channel: u64,
   message: u64,
   author:  u64,
}

#[derive(Default)]
struct State {
   people:       People,
   with_ignored: bool,
   hidden:       BTreeSet<u64>,
   cleaning:     u64,
   refreshing:   u64,
   failures:     u32,
   notes:        VecDeque<Note>,
   hooks:        Vec<Listener>,
   history:      Option<rest::Watch>,
}

impl State {
   fn update(&mut self) {
      let mut hidden = self.people.hidden(self.with_ignored);
      if let Some(me) = app::me() {
         hidden.remove(&me);
      }
      let somebody_new = hidden.difference(&self.hidden).next().is_some();
      self.hidden = hidden;
      if somebody_new {
         self.cleaning += 1;
         app::later(Hook::Clean, self.cleaning);
      }
   }

   fn note(&mut self, channel: u64, message: u64, author: u64) {
      if self.notes.len() >= MOST_NOTED {
         self.notes.pop_front();
      }
      self.notes.push_back(Note {
         channel,
         message,
         author,
      });
   }

   fn noted_messages(&mut self) -> BTreeMap<u64, Vec<u64>> {
      let hidden = &self.hidden;
      let mut channels: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
      self.notes.retain(|note| {
         let gone = hidden.contains(&note.author);
         if gone {
            channels.entry(note.channel).or_default().push(note.message);
         }
         !gone
      });
      channels
   }

   const fn wait(&self) -> u32 {
      if self.failures == 0 {
         return SETTLE_MS;
      }
      let tries = if self.failures > 7 { 7 } else { self.failures };
      let wait = FIRST_RETRY_MS * (1 << (tries - 1));
      if wait > LONGEST_RETRY_MS {
         LONGEST_RETRY_MS
      } else {
         wait
      }
   }
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn people_are(people: People) {
   STATE.with_borrow_mut(|state| {
      if state.people == people {
         return;
      }
      if let Err(err) = store::write(SAVED, &people.to_saved()) {
         app::warn(&format!(
            "the list of blocked people can't be saved: {}",
            err.name()
         ));
      }
      state.people = people;
      state.update();
   });
}

fn refresh_soon() {
   let request = STATE.with_borrow_mut(|state| {
      state.refreshing += 1;
      state.refreshing
   });
   app::later(Hook::Refresh, request);
}

async fn refresh() {
   let account = app::me();
   let answer = match rest::get(LIST.to_owned()).await {
      Ok(response) if response.status == 200 => response.body.tree(),
      Ok(response) => {
         app::warn(&format!(
            "the block list didn't load, status {}",
            response.status
         ));
         None
      },
      Err(err) => {
         app::note(&format!("the block list didn't load: {}", err.name()));
         None
      },
   };
   let Some(relationships) = answer else {
      STATE.with_borrow_mut(|state| state.failures = state.failures.saturating_add(1));
      refresh_soon();
      return;
   };
   STATE.with_borrow_mut(|state| state.failures = 0);
   if app::me() == account {
      people_are(People::from_list(&relationships));
   }
}

fn text_in(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Whole(number) => Some(number.to_string()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Nothing | Cell::Number(_) => None,
   }
}

async fn rows(query: &str, argument: String) -> Vec<Vec<Cell>> {
   match past::ask(query.to_owned(), vec![argument]).await {
      Ok(found) => found.rows,
      Err(err) => {
         app::warn(&format!("Discord's saved messages can't be read: {err}"));
         Vec::new()
      },
   }
}

async fn saved_messages(hidden: &BTreeSet<u64>) -> BTreeMap<u64, Vec<u64>> {
   let authors = hidden
      .iter()
      .map(|user| format!("\"{user}\""))
      .collect::<Vec<_>>()
      .join(",");
   let found = rows(
      "SELECT json_extract(CAST(v AS TEXT), '$.channel_id'), \
       json_extract(CAST(v AS TEXT), '$.id') FROM messages \
       WHERE CAST(json_extract(CAST(v AS TEXT), '$.author.id') AS TEXT) \
       IN (SELECT value FROM json_each(?))",
      format!("[{authors}]"),
   )
   .await;
   let mut channels: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
   for row in found {
      let id = |index: usize| text_in(row.get(index))?.parse::<u64>().ok();
      if let (Some(channel), Some(message)) = (id(0), id(1)) {
         channels.entry(channel).or_default().push(message);
      }
   }
   channels
}

async fn server_of(channel: u64) -> Option<u64> {
   let found = rows(
      "SELECT k FROM channels WHERE k LIKE ? LIMIT 1",
      format!("%:{channel:020}"),
   )
   .await;
   let key = text_in(found.first()?.first())?;
   let server = key.split(':').next()?.parse::<u64>().ok()?;
   (server != 0).then_some(server)
}

async fn take_out(channel: u64, messages: &[u64]) {
   let server = server_of(channel)
      .await
      .map(|server| format!(r#","guild_id":"{server}""#))
      .unwrap_or_default();
   for some in messages.chunks(MOST_AT_ONCE) {
      let ids = some
         .iter()
         .map(|message| format!("\"{message}\""))
         .collect::<Vec<_>>()
         .join(",");
      let event = format!(r#"{{"ids":[{ids}],"channel_id":"{channel}"{server}}}"#);
      if let Err(err) = events::feed(Event::MessageDeleteBulk, &event) {
         app::warn(&format!("saved messages can't be removed: {}", err.name()));
         return;
      }
   }
}

async fn clean(request: u64) {
   let open = STATE.with_borrow_mut(State::noted_messages);
   for (channel, messages) in open {
      take_out(channel, &messages).await;
   }
   for round in 0..CLEANING_ROUNDS {
      let hidden =
         STATE.with_borrow(|state| (state.cleaning == request).then(|| state.hidden.clone()));
      let Some(hidden) = hidden.filter(|hidden| !hidden.is_empty()) else {
         return;
      };
      let channels = saved_messages(&hidden).await;
      if channels.is_empty() && round > 0 {
         return;
      }
      for (channel, messages) in channels {
         take_out(channel, &messages).await;
      }
      app::sleep(SETTLE_MS).await;
   }
}

fn signed_in(ready: &Tree) {
   let account = ready.id("user/id");
   let front = app::me();
   if front.is_some() && account != front {
      return;
   }
   if let Some(relationships) = ready.at("relationships") {
      people_are(People::from_list(&relationships));
   }
}

struct NoBlockedMessages;

#[velacord_sdk::plugin(
   description: "Makes messages from people you blocked or ignored disappear completely, without the line that Discord leaves behind",
   warning: "Reads your block list from Discord and saves the IDs of blocked and ignored people on this PC. Deletes their messages from the message cache on this PC. Nothing is sent anywhere",
   version: "1.2.3",
   author: "Velacord",
   enabled: false,
   restart: true,
   tags: Hook,
   options: Options,
)]
impl Plugin for NoBlockedMessages {
   async fn start() -> Result<(), String> {
      let everywhere = Only::ALL;
      let hooks = vec![
         events::listen_first(Hook::Message, Event::MessageCreate, everywhere)?,
         events::listen_first(Hook::Message, Event::MessageUpdate, everywhere)?,
         events::listen(Hook::Ready, Event::Ready, everywhere)?,
         events::listen(Hook::Changed, Event::RelationshipAdd, everywhere)?,
         events::listen(Hook::Changed, Event::RelationshipUpdate, everywhere)?,
         events::listen(Hook::Removed, Event::RelationshipRemove, everywhere)?,
      ];
      let history = rest::hold_answers(
         Hook::History,
         &Route::to(Endpoint::Messages).only(Method::Get),
      );
      let saved = store::read(SAVED).and_then(|text| People::from_saved(&text));
      STATE.with_borrow_mut(|state| {
         state.with_ignored = Options::load().apply_to_ignored;
         state.people = saved.unwrap_or_default();
         state.hooks = hooks;
         state.history = Some(history);
         state.update();
      });
      refresh().await;
      Ok(())
   }

   fn passes(_tag: Hook, payload: &Heard) -> bool {
      let Some(author) = payload.author() else {
         return true;
      };
      STATE.with_borrow_mut(|state| {
         if state.hidden.contains(&author) {
            return false;
         }
         if payload.is(Event::MessageCreate)
            && let (Some(channel), Some(message)) = (payload.channel(), payload.id("id"))
         {
            state.note(channel, message, author);
         }
         true
      })
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      if tag == Hook::Ready {
         signed_in(&json);
         return;
      }
      let mut people = STATE.with_borrow(|state| state.people.clone());
      if tag == Hook::Removed {
         people.removed(&json);
      } else {
         people.changed(&json);
      }
      people_are(people);
      refresh_soon();
   }

   async fn held(_tag: Hook, request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if status != 200 {
         return None;
      }
      let messages = body.at("")?;
      let hidden = STATE.with_borrow_mut(|state| {
         if let Some(channel) = request.channel {
            for (message, author) in history::authors(&messages) {
               state.note(channel, message, author);
            }
         }
         state.hidden.clone()
      });
      if hidden.is_empty() {
         return None;
      }
      let body = history::without(&request, &messages, &hidden).await?;
      Some((status, body))
   }

   async fn later(tag: Hook, id: u64) {
      match tag {
         Hook::Clean => clean(id).await,
         Hook::Refresh => {
            app::sleep(STATE.with_borrow(State::wait)).await;
            if STATE.with_borrow(|state| state.refreshing == id) {
               refresh().await;
            }
         },
         Hook::Message | Hook::Ready | Hook::Changed | Hook::Removed | Hook::History => {},
      }
   }

   async fn account(_user: u64) {
      refresh().await;
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| {
         state.with_ignored = options.apply_to_ignored;
         state.update();
      });
   }
}
