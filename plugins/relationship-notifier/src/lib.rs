mod check;
mod history;
mod lists;
mod own;

use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      VecDeque,
   },
};

use velacord_sdk::{
   Tree,
   Verdict,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   options::{
      self,
      OptionRow,
      Switch,
      Value,
   },
   rest::{
      self,
      Method,
      Request,
      Route,
   },
   screen::{
      self,
      PictureShape,
   },
};

use crate::{
   history::Note,
   lists::{
      Entry,
      Kind,
      Lists,
      Saved,
   },
   own::{
      Deeds,
      Target,
   },
};

const OFFLINE: &str = "offline";
const CLEAR: &str = "clearHistory";
const ENTRY: &str = "entry-";
const RECIPIENT_GONE: &str = "CHANNEL_RECIPIENT_REMOVE";

const SETTLE_MS: u32 = 2_000;
const FIRST_LOOK_MS: u32 = 8_000;
const SECOND_LOOK_MS: u32 = 50_000;
const SAVE_EVERY_MS: u32 = 60 * 60 * 1000;
const MOST_NOTICES: usize = 5;

const FRIEND: i64 = 1;
const BLOCKED: i64 = 2;
const REQUEST: i64 = 3;
const GROUP_CHANNEL: i64 = 3;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   SignIn,
   PersonAdded,
   PersonRemoved,
   ServerAdded,
   ServerGone,
   ChannelKnown,
   ChannelGone,
   RecipientGone,
   Deed,
   Report,
   Look,
   Save,
}

struct Loss {
   me:    u64,
   kind:  Kind,
   id:    u64,
   entry: Entry,
}

struct State {
   me:       Option<u64>,
   lists:    Lists,
   added:    BTreeSet<(Kind, u64)>,
   gone:     BTreeSet<(Kind, u64)>,
   blocked:  BTreeSet<u64>,
   trusted:  bool,
   checked:  BTreeSet<u64>,
   round:    u64,
   deeds:    Deeds<Loss>,
   waiting:  VecDeque<Loss>,
   _events:  Vec<Listener>,
   _answers: Vec<rest::Watch>,
}

impl State {
   fn save(&self) {
      if let Some(me) = self.me
         && self.trusted
      {
         self.lists.save(me, app::clock());
      }
   }

   fn forget_account(&mut self) {
      self.me = None;
      self.lists = Lists::default();
      self.added.clear();
      self.gone.clear();
      self.blocked.clear();
      self.trusted = false;
   }

   fn put(&mut self, kind: Kind, id: u64, entry: Entry) {
      self.gone.remove(&(kind, id));
      self.added.insert((kind, id));
      let new = self.lists.of_mut(kind).insert(id, entry).is_none();
      if new {
         self.save();
      }
   }

   fn drop_quietly(&mut self, kind: Kind, id: u64) -> Option<Entry> {
      self.added.remove(&(kind, id));
      self.gone.insert((kind, id));
      self.lists.of_mut(kind).remove(&id)
   }

   fn lose(&mut self, kind: Kind, id: u64, fallback: Option<Entry>) {
      let Some(me) = self.me else {
         return;
      };
      if self.gone.contains(&(kind, id)) {
         return;
      }
      let Some(entry) = self.lists.of(kind).get(&id).cloned().or(fallback) else {
         return;
      };
      self.drop_quietly(kind, id);
      let loss = Loss {
         me,
         kind,
         id,
         entry,
      };
      match self.deeds.hold(Target::new(kind, id), app::clock(), loss) {
         Some(loss) => {
            self.waiting.push_back(loss);
            app::later(Hook::Report, 0);
         },
         None => self.save(),
      }
   }

   fn take_over(&mut self, me: u64, mut fresh: Lists) {
      if self.me == Some(me) {
         for (kind, id) in &self.gone {
            fresh.of_mut(*kind).remove(id);
         }
         for (kind, id) in &self.added {
            if let Some(entry) = self.lists.of(*kind).get(id) {
               fresh.of_mut(*kind).insert(*id, entry.clone());
            }
         }
      }
      self.me = Some(me);
      self.lists = fresh;
      self.trusted = true;
   }

   fn returned(&self, loss: &Loss) -> bool {
      let person = matches!(loss.kind, Kind::Friend | Kind::Request);
      self.me != Some(loss.me)
         || self.lists.of(loss.kind).contains_key(&loss.id)
         || (person && self.blocked.contains(&loss.id))
         || (loss.kind == Kind::Request && self.lists.of(Kind::Friend).contains_key(&loss.id))
   }
}

thread_local! {
   static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with_state<T>(run: impl FnOnce(&mut State) -> T) -> Option<T> {
   STATE.with_borrow_mut(|state| state.as_mut().map(run))
}

fn number(json: &Tree, key: &str) -> Option<u64> {
   json.field(key)?.as_id()
}

fn integer(json: &Tree, key: &str) -> Option<i64> {
   json.field(key)?.as_whole()
}

fn text(json: &Tree, key: &str) -> Option<String> {
   json.field(key)?.as_text()
}

const fn switch_of(kind: Kind) -> &'static str {
   match kind {
      Kind::Group => "groups",
      Kind::Server => "servers",
      Kind::Friend => "friends",
      Kind::Request => "requests",
   }
}

fn is_on(key: &str) -> bool {
   !matches!(options::read(key), Value::Switch(false))
}

fn show_settings() {
   let switch = |key: &str, title: &str, description: &str| {
      OptionRow {
         key:     key.to_owned(),
         title:   title.to_owned(),
         about:   Some(description.to_owned()),
         control: options::Control::Switch(Switch {
            on:    true,
            holds: None,
         }),
      }
   };
   let notes = app::me().map(history::load).unwrap_or_default();
   let title = if notes.is_empty() {
      "History".to_owned()
   } else {
      format!("History ({})", notes.len())
   };
   let mut rows = vec![
      switch(
         "friends",
         "Friends",
         "Someone is no longer on your friends list",
      ),
      switch(
         "requests",
         "Friend requests",
         "Someone takes back a friend request they sent you",
      ),
      switch(
         "servers",
         "Servers",
         "You were removed from a server, or it was deleted",
      ),
      switch("groups", "Groups", "You were removed from a group chat"),
      switch(
         OFFLINE,
         "While Discord was closed",
         "Compares your lists with the last time when Discord starts",
      ),
      OptionRow {
         key: CLEAR.to_owned(),
         title,
         about: Some("The last 50 entries, newest first. Press here to clear the list".to_owned()),
         control: options::Control::Button(None),
      },
   ];
   rows.extend(notes.iter().enumerate().map(|(place, note)| {
      OptionRow {
         key:     format!("{ENTRY}{place}"),
         title:   note.name.clone(),
         about:   Some(note.describe()),
         control: options::Control::Button(None),
      }
   }));
   options::show(&rows);
}

fn words(kind: Kind, name: &str, offline: bool) -> (&'static str, String) {
   let closed = "while Discord was closed";
   match (kind, offline) {
      (Kind::Friend, false) => {
         (
            "A friend is gone",
            format!(
               "{name} is no longer on your friends list. They removed or blocked you, or you did it on another device."
            ),
         )
      },
      (Kind::Friend, true) => {
         (
            "A friend is gone",
            format!(
               "{name} left your friends list {closed}. They removed or blocked you, or you did it on another device."
            ),
         )
      },
      (Kind::Request, false) => {
         (
            "A friend request is gone",
            format!("{name} took the request back, or you answered it on another device."),
         )
      },
      (Kind::Request, true) => {
         (
            "A friend request is gone",
            format!("The request from {name} disappeared {closed}."),
         )
      },
      (Kind::Server, false) => {
         (
            "You are out of a server",
            format!(
               "{name}: you were kicked or banned, the server was deleted, or you left on another device."
            ),
         )
      },
      (Kind::Server, true) => {
         (
            "You are out of a server",
            format!(
               "{name} is gone from your list {closed}. You were kicked or banned, it was deleted, or you left on another device."
            ),
         )
      },
      (Kind::Group, false) => {
         (
            "You are out of a group",
            format!("{name}: someone removed you, or you left on another device."),
         )
      },
      (Kind::Group, true) => {
         (
            "You are out of a group",
            format!(
               "{name} is gone from your list {closed}. Someone removed you, or you left on another device."
            ),
         )
      },
   }
}

fn remember(losses: &[Loss], offline: bool) {
   for loss in losses {
      history::add(
         loss.me,
         Note::new(loss.kind, &loss.entry.name, app::clock(), offline),
      );
   }
   show_settings();
}

fn announce(loss: &Loss, offline: bool) {
   let (title, body) = words(loss.kind, &loss.entry.name, offline);
   let Some(picture) = &loss.entry.picture else {
      screen::notify(&screen::Note::new(title, &body).stay());
      return;
   };
   let shape = if loss.kind == Kind::Server {
      PictureShape::Square
   } else {
      PictureShape::Circle
   };
   screen::notify(&screen::Note::new(title, &body).with(picture, shape).stay());
}

fn report(losses: Vec<Loss>, offline: bool) {
   let losses = losses
      .into_iter()
      .filter(|loss| is_on(switch_of(loss.kind)))
      .collect::<Vec<_>>();
   if losses.is_empty() {
      return;
   }
   remember(&losses, offline);
   for loss in losses.iter().take(MOST_NOTICES) {
      announce(loss, offline);
   }
   let more = losses.len().saturating_sub(MOST_NOTICES);
   if more > 0 {
      let body = format!("{more} more are in the plugin's settings under History.");
      screen::notify(&screen::Note::new("More is gone", &body).stay());
   }
}

fn picture_of(kind: Kind, id: u64) -> Option<String> {
   (kind == Kind::Friend).then(|| lists::person(id, None, None, None).picture)?
}

async fn look(last: bool) {
   let Some((me, mut lists)) = Lists::read().await else {
      return;
   };
   let checked = with_state(|state| state.checked.contains(&me)).unwrap_or(true);
   let mut lost = Vec::new();
   if !checked && let Some(saved) = Saved::load(me) {
      let missing = if is_on(OFFLINE) {
         check::missing_since(&saved, &mut lists, me, app::clock()).await
      } else {
         Vec::new()
      };
      lost.extend(missing.into_iter().map(|(kind, id, name)| {
         Loss {
            me,
            kind,
            id,
            entry: Entry {
               name,
               picture: picture_of(kind, id),
            },
         }
      }));
   }
   if app::me() != Some(me) {
      return;
   }
   with_state(|state| {
      if state.me == Some(me) {
         lost.retain(|loss| !state.gone.contains(&(loss.kind, loss.id)));
      }
      state.take_over(me, lists);
      if last {
         state.checked.insert(me);
      }
      state.save();
   });
   report(lost, true);
}

async fn learn_names() {
   if let Some((me, lists)) = Lists::read().await {
      with_state(|state| {
         if state.me != Some(me) {
            state.me = Some(me);
            state.lists = lists;
            state.trusted = false;
         }
      });
   }
   show_settings();
}

fn look_soon() {
   if let Some(round) = with_state(|state| {
      state.round += 1;
      state.round
   }) {
      app::later(Hook::Look, round);
   }
}

fn person_in(event: &Tree, id: u64) -> Option<Entry> {
   let user = event.at("user")?;
   Some(lists::person(
      id,
      text(&user, "global_name"),
      text(&user, "username"),
      text(&user, "avatar"),
   ))
}

fn person_added(state: &mut State, event: &Tree) {
   let (Some(id), Some(kind)) = (number(event, "id"), integer(event, "type")) else {
      return;
   };
   let known = |state: &State, kind: Kind| state.lists.of(kind).get(&id).cloned();
   let entry = person_in(event, id)
      .or_else(|| known(state, Kind::Friend))
      .or_else(|| known(state, Kind::Request))
      .unwrap_or_else(|| lists::person(id, None, None, None));
   if kind == BLOCKED {
      state.blocked.insert(id);
   } else {
      state.blocked.remove(&id);
   }
   if kind != REQUEST {
      state.drop_quietly(Kind::Request, id);
   }
   match kind {
      FRIEND => state.put(Kind::Friend, id, entry),
      REQUEST => state.put(Kind::Request, id, entry),
      _ => {
         if state.drop_quietly(Kind::Friend, id).is_some() {
            state.save();
         }
      },
   }
}

fn person_removed(state: &mut State, event: &Tree) {
   let Some(id) = number(event, "id") else {
      return;
   };
   state.blocked.remove(&id);
   match integer(event, "type") {
      Some(FRIEND) => {
         let unknown = lists::person(id, None, None, None);
         state.lose(Kind::Friend, id, Some(unknown));
      },
      Some(REQUEST) => {
         let unknown = lists::person(id, None, None, None);
         state.lose(Kind::Request, id, Some(unknown));
      },
      Some(_) => {},
      None => {
         state.lose(Kind::Friend, id, None);
         state.lose(Kind::Request, id, None);
      },
   }
}

fn server_in(event: &Tree, id: u64) -> Entry {
   let about = event.at("properties");
   let find = |key: &str| {
      about
         .as_ref()
         .and_then(|about| text(about, key))
         .or_else(|| text(event, key))
   };
   lists::server(id, find("name"), find("icon"))
}

fn group_in(event: &Tree, id: u64) -> Entry {
   let people = event
      .list("recipients")
      .iter()
      .filter_map(|person| text(person, "global_name").or_else(|| text(person, "username")))
      .collect::<Vec<_>>()
      .join(", ");
   lists::group(id, text(event, "name"), text(event, "icon"), Some(people))
}

fn follow(state: &mut State, tag: Hook, event: &Tree) {
   match tag {
      Hook::PersonAdded => person_added(state, event),
      Hook::PersonRemoved => person_removed(state, event),
      Hook::ServerAdded => {
         if let Some(id) = number(event, "id") {
            state.put(Kind::Server, id, server_in(event, id));
         }
      },
      Hook::ServerGone => {
         let unreachable = event.truth("unavailable").unwrap_or(false);
         if let Some(id) = number(event, "id").filter(|_| !unreachable) {
            state.lose(Kind::Server, id, None);
         }
      },
      Hook::ChannelKnown | Hook::ChannelGone => {
         let Some(id) = number(event, "id") else {
            return;
         };
         if integer(event, "type") != Some(GROUP_CHANNEL) {
            return;
         }
         if tag == Hook::ChannelKnown {
            state.put(Kind::Group, id, group_in(event, id));
         } else {
            state.lose(Kind::Group, id, Some(group_in(event, id)));
         }
      },
      Hook::RecipientGone => {
         let gone = event.at("user").and_then(|user| number(&user, "id"));
         if let Some(id) =
            number(event, "channel_id").filter(|_| gone.is_some() && gone == state.me)
         {
            state.lose(Kind::Group, id, Some(lists::group(id, None, None, None)));
         }
      },
      Hook::SignIn | Hook::Deed | Hook::Report | Hook::Look | Hook::Save => {},
   }
}

fn routes() -> Vec<Route> {
   let route = |method: Method, prefix: &str, suffix: Option<&str>| {
      Route::to(rest::Target::under(prefix, suffix)).only(method)
   };
   vec![
      route(Method::Delete, "/users/@me/relationships/", None),
      route(Method::Put, "/users/@me/relationships/", None),
      route(Method::Delete, "/users/@me/guilds/", None),
      route(Method::Delete, "/guilds/", None),
      route(Method::Post, "/guilds/", Some("/delete")),
      route(Method::Delete, "/channels/", None),
   ]
}

struct RelationshipNotifier;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Tells you when a friend, a friend request, a server or a group chat disappears from your account, and keeps a history",
   version: "1.1.3",
   author: "Velacord",
   warning: "Saves your friends, servers and groups on this PC to notice when one is gone, even after a restart",
)]
impl Plugin for RelationshipNotifier {
   async fn start() -> Result<(), String> {
      show_settings();
      let mut answers = Vec::new();
      for route in routes() {
         answers.push(rest::hold_requests(Hook::Deed, &route));
         answers.push(rest::follow(Hook::Deed, &route));
      }
      STATE.set(Some(State {
         me:       None,
         lists:    Lists::default(),
         added:    BTreeSet::new(),
         gone:     BTreeSet::new(),
         blocked:  BTreeSet::new(),
         trusted:  false,
         checked:  BTreeSet::new(),
         round:    0,
         deeds:    Deeds::new(),
         waiting:  VecDeque::new(),
         _events:  Vec::new(),
         _answers: answers,
      }));
      learn_names().await;
      for (tag, event) in [
         (Hook::PersonAdded, Event::RelationshipAdd.name()),
         (Hook::PersonAdded, Event::RelationshipUpdate.name()),
         (Hook::PersonRemoved, Event::RelationshipRemove.name()),
         (Hook::ServerAdded, Event::GuildCreate.name()),
         (Hook::ServerGone, Event::GuildDelete.name()),
         (Hook::ChannelKnown, Event::ChannelCreate.name()),
         (Hook::ChannelKnown, Event::ChannelUpdate.name()),
         (Hook::ChannelGone, Event::ChannelDelete.name()),
         (Hook::RecipientGone, RECIPIENT_GONE),
         (Hook::SignIn, Event::ReadySupplemental.name()),
      ] {
         let everywhere = Only::ALL;
         match events::listen(tag, event, everywhere) {
            Ok(subscription) => {
               with_state(|state| state._events.push(subscription));
            },
            Err(err) => {
               app::warn(&format!(
                  "{event} can't be read, some losses may be missed: {}",
                  err.name()
               ));
            },
         }
      }
      app::later(Hook::Save, 0);
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      if tag == Hook::SignIn {
         look_soon();
         return;
      }
      let event = payload;
      with_state(|state| {
         if state.me.is_some() && state.me == app::me() {
            follow(state, tag, &event);
         }
      });
   }

   fn asked(_tag: Hook, request: Request, _body: &Tree) -> Verdict {
      if let Some(target) = Target::of(&request) {
         with_state(|state| state.deeds.add(target, app::clock()));
      }
      Verdict::Keep
   }

   async fn answered(_tag: Hook, request: Request, status: u16, _body: &Tree) {
      if status < 400 {
         return;
      }
      if let Some(target) = Target::of(&request)
         && let Some(held) = with_state(|state| state.deeds.refused(target))
      {
         report(held, false);
      }
   }

   async fn later(tag: Hook, id: u64) {
      let current = || with_state(|state| state.round == id).unwrap_or(false);
      match tag {
         Hook::Report => {
            app::sleep(SETTLE_MS).await;
            let lost = with_state(|state| {
               let loss = state.waiting.pop_front()?;
               state.save();
               let returned = state.returned(&loss);
               (!returned).then_some(loss)
            });
            report(lost.flatten().into_iter().collect(), false);
         },
         Hook::Look => {
            app::sleep(FIRST_LOOK_MS).await;
            if !current() {
               return;
            }
            look(false).await;
            app::sleep(SECOND_LOOK_MS).await;
            if current() {
               look(true).await;
            }
         },
         Hook::Save => {
            loop {
               app::sleep(SAVE_EVERY_MS).await;
               with_state(|state| state.save());
            }
         },
         _ => {},
      }
   }

   async fn account(_user: u64) {
      with_state(State::forget_account);
      learn_names().await;
      look_soon();
   }

   async fn stop() {
      with_state(|state| state.save());
   }

   async fn pressed(key: String) {
      let Some(me) = app::me() else {
         return;
      };
      if key == CLEAR {
         history::clear(me);
         show_settings();
         screen::toast("History cleared");
         return;
      }
      let place = key
         .strip_prefix(ENTRY)
         .and_then(|place| place.parse::<usize>().ok());
      if let Some(note) = place.and_then(|place| history::load(me).into_iter().nth(place)) {
         screen::copy(&note.name);
         screen::toast("Name copied");
      }
   }
}
