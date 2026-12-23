use std::{
   collections::{
      BTreeMap,
      BTreeSet,
   },
   sync::{
      Mutex,
      MutexGuard,
      PoisonError,
      atomic::{
         AtomicU64,
         Ordering,
      },
   },
   thread,
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::PresenceRefusal;
use serde_json::{
   Value as Json,
   json,
};

const SLOTS: u32 = 10;
const ANSWER_WAIT: Duration = Duration::from_secs(10);
const SOON: Duration = Duration::from_secs(2);
const CHECK: Duration = Duration::from_secs(5);
const REFRESH_TIME: Duration = Duration::from_secs(60);
const REFRESHES: usize = 4;
const FRAME_MAX: usize = 64 << 10;
const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;

#[cfg(windows)]
#[path = "rich_presence/windows.rs"]
mod native;
#[cfg(not(windows))]
#[path = "rich_presence/unix.rs"]
mod native;

use native::Pipe;

impl Pipe {
   fn send(&self, op: u32, body: &Json) -> bool {
      self.write_all(&frame(op, body))
   }

   fn receive(&self, deadline: Instant) -> Option<(u32, Json)> {
      let mut head = [0_u8; 8];
      if !self.read_exact(&mut head, deadline) {
         return None;
      }
      let (op, len) = unframe_head(head)?;
      let mut body = vec![0_u8; len];
      if !self.read_exact(&mut body, deadline) {
         return None;
      }
      Some((op, serde_json::from_slice(&body).unwrap_or(Json::Null)))
   }

   fn answer(&self, nonce: Option<&str>, deadline: Instant) -> Option<Json> {
      loop {
         let (op, body) = self.receive(deadline)?;
         match op {
            OP_PING => {
               self.send(OP_PONG, &body);
            },
            OP_CLOSE => return Some(json!({ "evt": "ERROR", "data": body })),
            OP_FRAME if nonce.is_none() || body["nonce"].as_str() == nonce => return Some(body),
            _ => {},
         }
      }
   }

   fn drain(&self) {
      while self.waiting() {
         if self.receive(Instant::now() + Duration::from_millis(200)).is_none() {
            return;
         }
      }
   }
}

fn frame(op: u32, body: &Json) -> Vec<u8> {
   let body = body.to_string();
   let mut out = Vec::with_capacity(body.len() + 8);
   out.extend_from_slice(&op.to_le_bytes());
   out.extend_from_slice(&u32::try_from(body.len()).unwrap_or(u32::MAX).to_le_bytes());
   out.extend_from_slice(body.as_bytes());
   out
}

fn unframe_head(head: [u8; 8]) -> Option<(u32, usize)> {
   let op = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
   let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
   (len <= FRAME_MAX).then_some((op, len))
}

fn refused(answer: &Json) -> bool {
   answer["evt"].as_str() == Some("ERROR")
}

struct Link {
   application: u64,
   pipe:        Pipe,
}

struct Wanted {
   application: u64,
   activity:    Json,
}

struct Shown {
   wanted:    BTreeMap<String, Wanted>,
   links:     BTreeMap<String, Link>,
   account:   Option<u64>,
   connected: bool,
   keeping:   bool,
   first:     BTreeSet<String>,
   refreshed: Vec<Instant>,
}

static SHOWN: Mutex<Shown> = Mutex::new(Shown {
   wanted:    BTreeMap::new(),
   links:     BTreeMap::new(),
   account:   None,
   connected: false,
   keeping:   false,
   first:     BTreeSet::new(),
   refreshed: Vec::new(),
});
static NONCE: AtomicU64 = AtomicU64::new(1);

fn shown() -> MutexGuard<'static, Shown> {
   SHOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn connect(application: u64) -> Result<Link, PresenceRefusal> {
   let pipe = Pipe::ours().ok_or(PresenceRefusal::NoRichPresence)?;
   let hello = json!({ "v": 1, "client_id": application.to_string() });
   if !pipe.send(OP_HANDSHAKE, &hello) {
      return Err(PresenceRefusal::NoRichPresence);
   }
   let answer = pipe
      .answer(None, Instant::now() + ANSWER_WAIT)
      .ok_or(PresenceRefusal::Failed)?;
   if refused(&answer) || answer["evt"].as_str() != Some("READY") {
      log::warn!("rich presence: Discord turned down application {application}: {answer}");
      return Err(PresenceRefusal::BadApplication);
   }
   Ok(Link { application, pipe })
}

fn set_activity(link: &Link, activity: &Json) -> Result<(), PresenceRefusal> {
   link.pipe.drain();
   let nonce = format!("velacord-{}", NONCE.fetch_add(1, Ordering::Relaxed));
   let command = json!({
      "cmd": "SET_ACTIVITY",
      "args": { "pid": std::process::id(), "activity": activity },
      "nonce": nonce,
   });
   if !link.pipe.send(OP_FRAME, &command) {
      return Err(PresenceRefusal::NoRichPresence);
   }
   let answer = link
      .pipe
      .answer(Some(&nonce), Instant::now() + ANSWER_WAIT)
      .ok_or(PresenceRefusal::Failed)?;
   if refused(&answer) {
      log::warn!("rich presence: Discord refused the activity: {answer}");
      return Err(PresenceRefusal::Refused);
   }
   Ok(())
}

const fn comes_later(refusal: PresenceRefusal) -> bool {
   matches!(
      refusal,
      PresenceRefusal::NoRichPresence | PresenceRefusal::Failed
   )
}

fn id_of(activity: &Json) -> Option<u64> {
   let id = &activity["application_id"];
   id.as_u64().or_else(|| id.as_str()?.parse().ok())
}

fn behind_a_game(sessions: &Json, application: u64, own: &[u64]) -> bool {
   const GAME: u64 = 0;

   sessions.as_array().is_some_and(|sessions| {
      sessions.iter().any(|session| {
         let Some(all) = session["activities"].as_array() else {
            return false;
         };
         let Some(mine) = all.iter().find(|one| id_of(one) == Some(application)) else {
            return false;
         };
         all.iter().any(|other| {
            other["type"].as_u64() == Some(GAME)
               && !id_of(other).is_some_and(|id| own.contains(&id))
               && other["session_id"] == mine["session_id"]
               && other["created_at"].as_u64() >= mine["created_at"].as_u64()
         })
      })
   })
}

fn refreshed(mut activity: Json) -> Json {
   if let Some(start) = activity["timestamps"]["start"].as_u64() {
      activity["timestamps"]["start"] = Json::from(start ^ 1);
   } else {
      let instance = activity["instance"].as_bool().unwrap_or(false);
      activity["instance"] = Json::Bool(!instance);
   }
   activity
}

impl Shown {
   fn send(
      &mut self,
      plugin: &str,
      application: u64,
      activity: &Json,
   ) -> Result<(), PresenceRefusal> {
      if self
         .links
         .get(plugin)
         .is_some_and(|link| link.application != application)
      {
         self.links.remove(plugin);
      }
      if let Some(link) = self.links.get(plugin) {
         match set_activity(link, activity) {
            Err(refusal) if comes_later(refusal) => {
               self.links.remove(plugin);
            },
            done => return done,
         }
      }
      let link = connect(application)?;
      self.connected = true;
      let done = set_activity(&link, activity);
      if done.is_ok() {
         self.links.insert(plugin.to_owned(), link);
      }
      done
   }

   fn follow_account(&mut self, account: Option<u64>) {
      if account.is_none() || account == self.account {
         return;
      }
      if self.account.is_some() {
         self.links.clear();
      }
      self.account = account;
   }

   fn missing(&self) -> Vec<String> {
      self
         .wanted
         .keys()
         .filter(|plugin| !self.links.get(*plugin).is_some_and(|link| link.pipe.alive()))
         .cloned()
         .collect()
   }

   fn restore(&mut self) -> bool {
      self.follow_account(crate::front_account::user());
      let mut all = true;
      for plugin in self.missing() {
         self.links.remove(&plugin);
         let Some(Wanted {
            application,
            activity,
         }) = self.wanted.remove(&plugin)
         else {
            continue;
         };
         match self.send(&plugin, application, &activity) {
            Ok(()) => log::info!("rich presence: the activity of {plugin} is shown again"),
            Err(refusal) if comes_later(refusal) => all = false,
            Err(_) => continue,
         }
         self.wanted.insert(plugin, Wanted {
            application,
            activity,
         });
      }
      all
   }

   fn move_to_front(&mut self, sessions: &Json) {
      self.refreshed.retain(|at| at.elapsed() < REFRESH_TIME);
      if self.refreshed.len() >= REFRESHES {
         return;
      }
      let own = self
         .wanted
         .values()
         .map(|wanted| wanted.application)
         .collect::<Vec<_>>();
      let Some(plugin) = self
         .first
         .iter()
         .find(|plugin| {
            self
               .wanted
               .get(*plugin)
               .is_some_and(|wanted| behind_a_game(sessions, wanted.application, &own))
         })
         .cloned()
      else {
         return;
      };
      let Some(Wanted {
         application,
         activity,
      }) = self.wanted.remove(&plugin)
      else {
         return;
      };
      let level = if self.refreshed.is_empty() {
         log::Level::Info
      } else {
         log::Level::Debug
      };
      self.refreshed.push(Instant::now());
      let activity = refreshed(activity);
      match self.send(&plugin, application, &activity) {
         Ok(()) => {
            log::log!(level, "rich presence: the activity of {plugin} is in front of the game again");
         },
         Err(refusal) => {
            log::warn!("rich presence: the activity of {plugin} stays behind the game: {refusal:?}");
         },
      }
      self.wanted.insert(plugin, Wanted {
         application,
         activity,
      });
   }

   fn has_buttons(&self) -> bool {
      self.wanted.values().any(|wanted| {
         wanted.activity["buttons"]
            .as_array()
            .is_some_and(|buttons| !buttons.is_empty())
      })
   }

   fn tell_buttons(&self) {
      #[cfg(all(windows, x86_desktop))]
      crate::own_buttons::set(self.has_buttons());
   }

   fn keep(&mut self) {
      if self.keeping {
         return;
      }
      self.keeping = thread::Builder::new()
         .name("velacord-activity".to_owned())
         .spawn(keep_shown)
         .inspect_err(|err| log::warn!("rich presence: {err}"))
         .is_ok();
   }
}

fn keep_shown() {
   let mut pause = SOON;
   loop {
      thread::sleep(pause);
      let mut shown = shown();
      if shown.wanted.is_empty() {
         shown.keeping = false;
         return;
      }
      pause = if shown.restore() { CHECK } else { SOON };
      if !shown.first.is_empty()
         && let Some(sessions) = phoenix_runtime::wasm::imports::own_sessions()
      {
         shown.move_to_front(&sessions);
      }
      shown.tell_buttons();
   }
}

pub fn show(plugin: &str, application: u64, activity: &Json) -> Result<(), PresenceRefusal> {
   let mut shown = shown();
   let done = shown.send(plugin, application, activity);
   if done.is_err_and(|refusal| !comes_later(refusal)) {
      shown.wanted.remove(plugin);
      shown.tell_buttons();
      return done;
   }
   shown.wanted.insert(plugin.to_owned(), Wanted {
      application,
      activity: activity.clone(),
   });
   shown.tell_buttons();
   shown.keep();
   if done.is_err() && !shown.connected {
      log::info!("rich presence: {plugin} waits until Discord is ready");
      return Ok(());
   }
   done
}

pub fn keep_first(plugin: &str, on: bool) {
   let mut shown = shown();
   if on {
      shown.first.insert(plugin.to_owned());
   } else {
      shown.first.remove(plugin);
   }
}

pub fn clear(plugin: &str) {
   let mut shown = shown();
   shown.wanted.remove(plugin);
   shown.first.remove(plugin);
   shown.tell_buttons();
   let link = shown.links.remove(plugin);
   drop(shown);
   if let Some(link) = link {
      link.pipe.send(OP_CLOSE, &json!({}));
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn frames_are_little_endian_op_and_length() {
      let bytes = frame(OP_FRAME, &json!({ "a": 1 }));
      assert_eq!(&bytes[..4], &1_u32.to_le_bytes());
      assert_eq!(&bytes[4..8], &7_u32.to_le_bytes());
      assert_eq!(&bytes[8..], br#"{"a":1}"#);
      let head = <[u8; 8]>::try_from(&bytes[..8]).unwrap();
      assert_eq!(unframe_head(head), Some((OP_FRAME, 7)));
   }

   #[test]
   fn oversized_frames_are_dropped() {
      let mut head = [0_u8; 8];
      head[4..].copy_from_slice(&u32::MAX.to_le_bytes());
      assert_eq!(unframe_head(head), None);
   }

   #[test]
   fn errors_count_as_refused() {
      assert!(refused(&json!({ "evt": "ERROR", "data": { "code": 4000 } })));
      assert!(!refused(&json!({ "evt": null, "cmd": "SET_ACTIVITY" })));
   }

   #[test]
   fn an_early_activity_stays_wanted_and_a_refused_one_does_not() {
      assert!(comes_later(PresenceRefusal::NoRichPresence));
      assert!(comes_later(PresenceRefusal::Failed));
      assert!(!comes_later(PresenceRefusal::BadApplication));
      assert!(!comes_later(PresenceRefusal::Refused));
   }

   #[test]
   fn a_missing_link_is_noticed() {
      let mut shown = Shown {
         wanted:    BTreeMap::new(),
         links:     BTreeMap::new(),
         account:   None,
         connected: false,
         keeping:   false,
         first:     BTreeSet::new(),
         refreshed: Vec::new(),
      };
      assert!(shown.missing().is_empty());
      shown.wanted.insert("one".to_owned(), Wanted {
         application: 1,
         activity:    json!({}),
      });
      assert_eq!(shown.missing(), ["one"]);
      assert!(!shown.has_buttons());
      shown.wanted.insert("two".to_owned(), Wanted {
         application: 1,
         activity:    json!({ "buttons": [{ "label": "First" }] }),
      });
      assert!(shown.has_buttons());
      shown.follow_account(Some(7));
      shown.follow_account(None);
      assert_eq!(shown.account, Some(7));
   }

   fn session(activities: &Json) -> Json {
      json!([{ "session_id": "all", "activities": activities }])
   }

   #[test]
   fn only_a_newer_game_on_this_computer_is_in_front() {
      let mine = json!({ "type": 0, "application_id": "7", "session_id": "a", "created_at": 100 });
      let game = |created: u64, session: &str| {
         json!({ "type": 0, "application_id": "9", "session_id": session, "created_at": created })
      };
      assert!(behind_a_game(&session(&json!([mine, game(100, "a")])), 7, &[7]));
      assert!(behind_a_game(&session(&json!([game(200, "a"), mine])), 7, &[7]));
      assert!(!behind_a_game(&session(&json!([game(50, "a"), mine])), 7, &[7]));
      assert!(!behind_a_game(&session(&json!([game(200, "b"), mine])), 7, &[7]));
      assert!(!behind_a_game(&session(&json!([game(200, "a"), mine])), 7, &[7, 9]));
      assert!(!behind_a_game(&session(&json!([game(200, "a")])), 7, &[7]));
      let song = json!({ "type": 2, "session_id": "a", "created_at": 200 });
      assert!(!behind_a_game(&session(&json!([song, mine])), 7, &[7]));
   }

   #[test]
   fn a_refresh_changes_nothing_anyone_can_see() {
      let timed = refreshed(json!({ "details": "x", "timestamps": { "start": 1_798_065_893_478_u64 } }));
      assert_eq!(timed["timestamps"]["start"], 1_798_065_893_479_u64);
      assert_eq!(refreshed(timed)["timestamps"]["start"], 1_798_065_893_478_u64);
      let plain = refreshed(json!({ "details": "x", "instance": false }));
      assert_eq!(plain, json!({ "details": "x", "instance": true }));
   }
}
