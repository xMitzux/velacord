use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use crate::{
   FromJson,
   Tree,
   app,
   data::Kind,
   names::{
      self,
      Person,
   },
};

pub const EVENTS: [&str; 9] = [
   "CALL_CREATE",
   "CALL_DELETE",
   "GUILD_CREATE",
   "GUILD_DELETE",
   "PASSIVE_UPDATE_V2",
   "READY",
   "READY_SUPPLEMENTAL",
   "VOICE_STATE_UPDATE",
   "VOICE_STATE_UPDATE_BATCH",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Voice {
   pub channel: u64,
   pub guild:   Option<u64>,
   pub mute:    bool,
   pub deaf:    bool,
   pub stream:  bool,
   pub video:   bool,
   pub since:   u64,
}

#[derive(Clone, Copy, Debug)]
pub struct Change {
   pub user:    u64,
   pub before:  Option<Voice>,
   pub after:   Option<Voice>,
   pub seeding: bool,
}

#[derive(FromJson)]
struct Member {
   nick: Option<String>,
   user: Option<Person>,
}

#[derive(Default, FromJson)]
struct State {
   user_id:     u64,
   channel_id:  Option<u64>,
   guild_id:    Option<u64>,
   #[json(usual)]
   mute:        bool,
   #[json(usual)]
   self_mute:   bool,
   #[json(usual)]
   deaf:        bool,
   #[json(usual)]
   self_deaf:   bool,
   #[json(usual)]
   self_stream: bool,
   #[json(usual)]
   self_video:  bool,
   member:      Option<Member>,
}

#[derive(FromJson)]
struct Named {
   id: Option<u64>,
}

#[derive(FromJson)]
struct Guild {
   id:           Option<u64>,
   properties:   Option<Named>,
   voice_states: Option<Vec<State>>,
}

#[derive(FromJson)]
struct Start {
   guilds: Option<Vec<Guild>>,
}

#[derive(FromJson)]
struct Passive {
   guild_id: Option<u64>,
   #[json(usual, name = "updated_voice_states")]
   moved:    Vec<State>,
   #[json(usual, name = "removed_voice_states")]
   gone:     Vec<u64>,
}

#[derive(FromJson)]
struct Call {
   channel_id:   Option<u64>,
   #[json(usual)]
   voice_states: Vec<State>,
}

impl Voice {
   fn shown(self) -> Self {
      Self {
         guild: None,
         since: 0,
         ..self
      }
   }

   #[must_use]
   pub fn same_state(&self, other: &Self) -> bool {
      self.shown() == other.shown()
   }
}

impl Change {
   fn moved(&self) -> bool {
      self.before.map(|voice| voice.channel) != self.after.map(|voice| voice.channel)
   }

   #[must_use]
   pub fn joined(&self) -> Option<u64> {
      self
         .after
         .filter(|_| self.moved())
         .map(|voice| voice.channel)
   }

   #[must_use]
   pub fn left(&self) -> Option<u64> {
      self
         .before
         .filter(|_| self.moved())
         .map(|voice| voice.channel)
   }

   #[must_use]
   pub fn started_stream(&self) -> bool {
      self.after.is_some_and(|voice| voice.stream)
         && (self.moved() || !self.before.is_some_and(|voice| voice.stream))
   }

   #[must_use]
   pub fn stopped_stream(&self) -> bool {
      self.before.is_some_and(|voice| voice.stream)
         && (self.moved() || !self.after.is_some_and(|voice| voice.stream))
   }
}

#[derive(Default)]
struct Live {
   people:  HashMap<u64, Voice>,
   changes: Vec<Change>,
   seeding: bool,
   now:     u64,
}

impl Live {
   fn put(&mut self, user: u64, next: Option<Voice>) {
      let before = self.people.get(&user).copied();
      if before.map(Voice::shown) == next.map(Voice::shown) {
         return;
      }
      let after = next.map(|next| {
         let stayed = before.filter(|before| before.channel == next.channel);
         Voice {
            since: stayed.map_or(next.since, |before| before.since),
            ..next
         }
      });
      match after {
         Some(voice) => self.people.insert(user, voice),
         None => self.people.remove(&user),
      };
      self.changes.push(Change {
         user,
         before,
         after,
         seeding: self.seeding,
      });
   }

   fn hear(&mut self, state: State, guild: Option<u64>, call: Option<u64>) {
      if let Some(member) = state.member {
         let user = member.user.unwrap_or_default();
         let name = names::first([member.nick, user.global_name, user.username]);
         names::learn(state.user_id, &name.unwrap_or_default());
      }
      let voice = state.channel_id.map(|channel| {
         Voice {
            channel: call.unwrap_or(channel),
            guild:   state.guild_id.or(guild),
            mute:    state.self_mute || state.mute,
            deaf:    state.self_deaf || state.deaf,
            stream:  state.self_stream,
            video:   state.self_video,
            since:   self.now,
         }
      });
      self.put(state.user_id, voice);
   }

   fn hear_all(&mut self, states: Vec<State>, guild: Option<u64>, call: Option<u64>) {
      for state in states {
         self.hear(state, guild, call);
      }
   }

   fn drop_all(&mut self, gone: impl Fn(u64, &Voice) -> bool) {
      let people = self.people.iter();
      let gone: Vec<u64> = people
         .filter(|(user, voice)| gone(**user, voice))
         .map(|(user, _)| *user)
         .collect();
      for user in gone {
         self.put(user, None);
      }
   }

   fn fill_guild(&mut self, guild: u64, states: Vec<State>) {
      let here: HashSet<u64> = states.iter().map(|state| state.user_id).collect();
      self.hear_all(states, Some(guild), None);
      self.drop_all(|user, voice| voice.guild == Some(guild) && !here.contains(&user));
   }

   fn fill_guilds(&mut self, start: Start) {
      for guild in start.guilds.into_iter().flatten() {
         let id = guild.id.or_else(|| guild.properties?.id);
         if let (Some(id), Some(states)) = (id, guild.voice_states) {
            self.fill_guild(id, states);
         }
      }
   }

   fn passive(&mut self, update: Passive) {
      let guild = update.guild_id;
      self.hear_all(update.moved, guild, None);
      self.drop_all(|user, voice| voice.guild == guild && update.gone.contains(&user));
   }
}

thread_local! {
   static LIVE: RefCell<Live> = RefCell::default();
}

pub fn handle(event: &str, json: &Tree) -> Vec<Change> {
   LIVE.with_borrow_mut(|live| {
      live.now = app::clock();
      live.seeding = !matches!(
         event,
         "CALL_DELETE" | "PASSIVE_UPDATE_V2" | "VOICE_STATE_UPDATE" | "VOICE_STATE_UPDATE_BATCH"
      );
      match event {
         "VOICE_STATE_UPDATE" => live.hear_all(json.read().into_iter().collect(), None, None),
         "VOICE_STATE_UPDATE_BATCH" => {
            let list = match json.sort() {
               Kind::List => json.read(),
               _ => json.at("voice_states").and_then(|list| list.read()),
            };
            live.hear_all(list.unwrap_or_default(), None, None);
         },
         "PASSIVE_UPDATE_V2" => {
            if let Some(update) = json.read() {
               live.passive(update);
            }
         },
         "READY" | "READY_SUPPLEMENTAL" => {
            if event == "READY" && !app::is_other_login(json) {
               live.drop_all(|_, _| true);
            }
            if let Some(start) = json.read() {
               live.fill_guilds(start);
            }
         },
         "GUILD_CREATE" | "GUILD_DELETE" => {
            if let Some(guild) = json.read::<Guild>()
               && let Some(id) = guild.id
            {
               let states = guild.voice_states.filter(|_| event == "GUILD_CREATE");
               live.fill_guild(id, states.unwrap_or_default());
            }
         },
         "CALL_CREATE" => {
            if let Some(call) = json.read::<Call>() {
               live.hear_all(call.voice_states, None, call.channel_id);
            }
         },
         "CALL_DELETE" => {
            if let Some(channel) = json.channel() {
               live.drop_all(|_, voice| voice.channel == channel && voice.guild.is_none());
            }
         },
         _ => {},
      }
      std::mem::take(&mut live.changes)
   })
}

#[must_use]
pub fn of(user: u64) -> Option<Voice> {
   LIVE.with_borrow(|live| live.people.get(&user).copied())
}

fn some_of(wanted: impl Fn(&Voice) -> bool) -> Vec<(u64, Voice)> {
   LIVE.with_borrow(|live| {
      let people = live.people.iter().filter(|(_, voice)| wanted(voice));
      people.map(|(user, voice)| (*user, *voice)).collect()
   })
}

#[must_use]
pub fn everyone() -> Vec<(u64, Voice)> {
   some_of(|_| true)
}

#[must_use]
pub fn in_channel(channel: u64) -> Vec<(u64, Voice)> {
   let mut people = some_of(|voice| voice.channel == channel);
   people.sort_by_key(|(_, voice)| voice.since);
   people
}

fn amount(wanted: impl Fn(&Voice) -> bool) -> usize {
   LIVE.with_borrow(|live| live.people.values().filter(|voice| wanted(voice)).count())
}

#[must_use]
pub fn count_in(channel: u64) -> usize {
   amount(|voice| voice.channel == channel)
}

#[must_use]
pub fn count_in_guild(guild: u64) -> usize {
   amount(|voice| voice.guild == Some(guild))
}

#[must_use]
pub fn net(changes: Vec<Change>) -> Vec<Change> {
   let mut places: HashMap<u64, usize> = HashMap::new();
   let mut net: Vec<Change> = Vec::with_capacity(changes.len());
   for change in changes {
      let place = *places.entry(change.user).or_insert(net.len());
      match net.get_mut(place) {
         Some(first) => {
            first.after = change.after;
            first.seeding &= change.seeding;
         },
         None => net.push(change),
      }
   }
   net.retain(|change| change.before.map(Voice::shown) != change.after.map(Voice::shown));
   net
}

#[cfg(test)]
mod tests {
   use super::*;

   fn state(user: u64, channel: impl Into<Option<u64>>) -> State {
      State {
         user_id: user,
         channel_id: channel.into(),
         ..State::default()
      }
   }

   fn at(now: u64) -> Live {
      Live {
         now,
         ..Live::default()
      }
   }

   #[test]
   fn the_time_in_a_channel_survives_a_mute_but_not_a_move() {
      let mut live = at(10);
      live.hear(state(1, 50), Some(9), None);
      live.now = 20;
      live.hear(
         State {
            self_mute: true,
            ..state(1, 50)
         },
         None,
         None,
      );
      assert_eq!(live.people[&1].since, 10);
      assert!(live.people[&1].mute);
      live.now = 30;
      live.hear(state(1, 51), Some(9), None);
      assert_eq!(live.people[&1].since, 30);

      let last = live.changes.last().unwrap();
      assert_eq!((last.joined(), last.left()), (Some(51), Some(50)));
      assert_eq!(live.changes[1].joined(), None);
      assert_eq!(live.changes.len(), 3);
   }

   #[test]
   fn the_same_news_twice_changes_nothing() {
      let mut live = at(1);
      live.hear(state(1, 50), Some(9), None);
      live.hear(state(1, 50), Some(9), None);
      live.hear(state(2, None), Some(9), None);
      assert_eq!(live.changes.len(), 1);
   }

   #[test]
   fn a_server_list_replaces_who_was_there() {
      let mut live = at(1);
      live.hear(state(1, 50), Some(9), None);
      live.hear(state(2, 50), Some(9), None);
      live.hear(state(3, 70), Some(8), None);
      live.fill_guild(9, vec![state(2, 50), state(4, 51)]);
      let mut here: Vec<u64> = live.people.keys().copied().collect();
      here.sort_unstable();
      assert_eq!(here, [2, 3, 4]);
      live.passive(Passive {
         guild_id: Some(9),
         moved:    vec![state(5, 51)],
         gone:     vec![3, 4],
      });
      assert!(live.people.contains_key(&3), "another server's list");
      assert!(!live.people.contains_key(&4));
      assert_eq!(live.people[&5].guild, Some(9));
   }

   #[test]
   fn a_call_names_the_channel_for_everyone_in_it() {
      let mut live = at(1);
      live.hear_all(vec![state(1, 5), state(2, None)], None, Some(77));
      assert_eq!(live.people[&1].channel, 77);
      assert!(!live.people.contains_key(&2));
   }

   #[test]
   fn streams_start_and_stop_with_the_channel() {
      let voice = |channel, stream| {
         Some(Voice {
            channel,
            guild: None,
            mute: false,
            deaf: false,
            stream,
            video: false,
            since: 0,
         })
      };
      for (before, after, started, stopped) in [
         (None, voice(1, true), true, false),
         (voice(1, false), voice(1, true), true, false),
         (voice(1, true), voice(1, true), false, false),
         (voice(1, true), voice(2, true), true, true),
         (voice(1, true), voice(1, false), false, true),
         (voice(1, true), None, false, true),
         (None, voice(1, false), false, false),
      ] {
         let change = Change {
            user: 1,
            before,
            after,
            seeding: false,
         };
         assert_eq!(
            (change.started_stream(), change.stopped_stream()),
            (started, stopped),
            "{change:?}"
         );
      }
   }

   #[test]
   fn there_and_back_again_is_no_news() {
      let mut live = at(1);
      live.seeding = true;
      live.hear(state(1, 50), None, None);
      live.hear(state(2, 50), None, None);
      live.seeding = false;
      live.put(1, None);
      let net = net(live.changes);
      assert_eq!(net.len(), 1);
      assert_eq!((net[0].user, net[0].seeding), (2, true));
   }
}
