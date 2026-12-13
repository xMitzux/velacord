use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
   },
};

use exports::velacord::plugin::ui_handler::Event as UiEvent;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   host::{
      current_user,
      now,
   },
   log::{
      Level,
      write,
   },
   navigation::{
      NavigationError,
      open_channel,
   },
   stores::{
      Cell,
      sql,
   },
   types::Place,
   ui::{
      Mounted,
      Shortcut,
      add_shortcut,
      current_place,
      toast,
   },
};

const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;
const DM_KEYS: &str = "00000000000000000000:%";
const MINUTE_MS: u64 = 60_000;
const HOUR_MS: u64 = 3_600_000;
const DAY_MS: u64 = 86_400_000;
const CYCLE_FORGET_MS: u64 = 120_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Command,
   Shortcut,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Choice)]
enum Order {
   #[default]
   #[choice(value = "oldest", label = "Longest waiting first")]
   Oldest,
   #[choice(value = "newest", label = "Newest first")]
   Newest,
}

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(key = "order", title = "Which chat comes first", default = Order::Oldest)]
   order:    Order,
   #[setting(
      key = "shortcut",
      title = "Open with Ctrl+Alt+U",
      description = "Press it again to go to the next person who is waiting",
      default = true
   )]
   shortcut: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Waiting {
   channel: u64,
   user:    u64,
   message: u64,
}

#[derive(Default)]
struct State {
   order:      Order,
   visited:    HashSet<u64>,
   last_press: u64,
   command:    Option<Command>,
   shortcut:   Option<Mounted>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
   .filter(|text| !text.trim().is_empty())
}

fn cell_id(cell: Option<&Cell>) -> Option<u64> {
   match cell? {
      Cell::Integer(number) => u64::try_from(*number).ok(),
      other => cell_text(Some(other))?.trim().parse().ok(),
   }
}

async fn rows(query: &str, args: Vec<String>, what: &str) -> Vec<Vec<Cell>> {
   match sql(query.to_owned(), args).await {
      Ok(found) => found.rows,
      Err(err) => {
         write(Level::Warn, &format!("next-unanswered: reading {what}: {err}"));
         Vec::new()
      },
   }
}

async fn direct_messages() -> HashMap<u64, u64> {
   rows(
      "SELECT substr(k, 22), json_extract(CAST(v AS TEXT), '$.recipient_ids[0]') FROM channels \
       WHERE k LIKE ? AND json_extract(CAST(v AS TEXT), '$.type') = 1",
      vec![DM_KEYS.to_owned()],
      "direct messages",
   )
   .await
   .iter()
   .filter_map(|row| Some((cell_id(row.first())?, cell_id(row.get(1))?)))
   .collect()
}

async fn last_messages() -> Vec<(u64, u64, Option<u64>)> {
   rows(
      "SELECT substr(m.k, 1, 20), substr(m.k, 22), json_extract(CAST(m.v AS TEXT), '$.author.id') \
       FROM messages m JOIN (SELECT MAX(k) AS newest FROM messages WHERE substr(k, 1, 20) IN \
       (SELECT substr(k, 22) FROM channels WHERE k LIKE ? AND json_extract(CAST(v AS TEXT), \
       '$.type') = 1) GROUP BY substr(k, 1, 20)) last ON m.k = last.newest",
      vec![DM_KEYS.to_owned()],
      "last messages",
   )
   .await
   .iter()
   .filter_map(|row| Some((cell_id(row.first())?, cell_id(row.get(1))?, cell_id(row.get(2)))))
   .collect()
}

async fn blocked() -> HashSet<u64> {
   rows(
      "SELECT coalesce(json_extract(CAST(v AS TEXT), '$.user_id'), json_extract(CAST(v AS TEXT), \
       '$.id')) FROM relationships WHERE json_extract(CAST(v AS TEXT), '$.type') = 2",
      Vec::new(),
      "blocked users",
   )
   .await
   .iter()
   .filter_map(|row| cell_id(row.first()))
   .collect()
}

async fn user_name(user: u64) -> String {
   rows(
      "SELECT coalesce(json_extract(CAST(v AS TEXT), '$.global_name'), \
       json_extract(CAST(v AS TEXT), '$.username')) FROM users WHERE k = ? LIMIT 1",
      vec![format!("{user:020}")],
      "a name",
   )
   .await
   .first()
   .and_then(|row| cell_text(row.first()))
   .unwrap_or_else(|| "someone".to_owned())
}

fn waiting_list(
   people: &HashMap<u64, u64>,
   last: &[(u64, u64, Option<u64>)],
   me: u64,
   blocked: &HashSet<u64>,
   order: Order,
) -> Vec<Waiting> {
   let mut waiting = last
      .iter()
      .filter_map(|&(channel, message, author)| {
         let user = *people.get(&channel)?;
         let author = author?;
         (author != me && author == user && !blocked.contains(&user)).then_some(Waiting {
            channel,
            user,
            message,
         })
      })
      .collect::<Vec<_>>();
   waiting.sort_by_key(|waiting| waiting.message);
   if order == Order::Newest {
      waiting.reverse();
   }
   waiting
}

fn choose(waiting: &[Waiting], open: Option<u64>, visited: &mut HashSet<u64>) -> Option<Waiting> {
   let candidates = waiting
      .iter()
      .filter(|waiting| Some(waiting.channel) != open)
      .copied()
      .collect::<Vec<_>>();
   let pick = candidates
      .iter()
      .find(|waiting| !visited.contains(&waiting.channel))
      .or_else(|| {
         visited.clear();
         candidates.first()
      })
      .copied()?;
   visited.insert(pick.channel);
   Some(pick)
}

fn waited(ms: u64) -> String {
   if ms < HOUR_MS {
      format!("{} min", (ms / MINUTE_MS).max(1))
   } else if ms < 2 * DAY_MS {
      format!("{} h", ms / HOUR_MS)
   } else {
      format!("{} days", ms / DAY_MS)
   }
}

async fn open_next() {
   let Some(me) = current_user() else {
      toast("Discord is still loading, try again in a moment");
      return;
   };
   let people = direct_messages().await;
   let last = last_messages().await;
   let blocked = blocked().await;
   let at = now();
   let open = current_place().channel;
   let pick = STATE.with_borrow_mut(|state| {
      if at.saturating_sub(state.last_press) > CYCLE_FORGET_MS {
         state.visited.clear();
      }
      state.last_press = at;
      let waiting = waiting_list(&people, &last, me, &blocked, state.order);
      let only_open = !waiting.is_empty() && waiting.iter().all(|waiting| Some(waiting.channel) == open);
      (choose(&waiting, open, &mut state.visited), only_open)
   });
   let Some(waiting) = pick.0 else {
      toast(if pick.1 {
         "Only the chat you have open is waiting for an answer"
      } else {
         "Nobody is waiting for an answer"
      });
      return;
   };
   let name = user_name(waiting.user).await;
   let sent = (waiting.message >> 22) + DISCORD_EPOCH_MS;
   match open_channel(None, waiting.channel) {
      Ok(()) => {
         toast(&format!(
            "Opening your chat with {name} (waiting {})",
            waited(at.saturating_sub(sent))
         ));
      },
      Err(NavigationError::TooFast) => toast("One moment, still opening"),
      Err(err) => {
         write(Level::Warn, &format!("next-unanswered: open: {}", err.name()));
         toast("Couldn't open that chat");
      },
   }
}

fn sync_shortcut(on: bool) {
   if !on {
      STATE.with_borrow_mut(|state| state.shortcut = None);
      return;
   }
   if STATE.with_borrow(|state| state.shortcut.is_some()) {
      return;
   }
   let shortcut = Shortcut {
      key:   "u".to_owned(),
      ctrl:  true,
      shift: false,
      alt:   true,
   };
   match add_shortcut(Hook::Shortcut.into(), &shortcut) {
      Ok(held) => STATE.with_borrow_mut(|state| state.shortcut = Some(held)),
      Err(err) => write(Level::Info, &format!("next-unanswered: no shortcut: {}", err.name())),
   }
}

struct NextUnanswered;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway, navigation],
   settings: Options,
   description: "Adds /nextdm and Ctrl+Alt+U to open the next DM where someone is still waiting for your answer",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for NextUnanswered {
   async fn init() -> Result<(), String> {
      let options = Options::load();
      let command = register(
         Hook::Command.into(),
         "nextdm",
         "Open the next DM where someone is waiting for your answer",
         None,
      )
      .inspect_err(|err| write(Level::Info, &format!("next-unanswered: no command: {}", err.name())))
      .ok();
      STATE.with_borrow_mut(|state| {
         state.order = options.order;
         state.command = command;
      });
      sync_shortcut(options.shortcut);
      Ok(())
   }

   async fn command(_tag: Hook, _args: String, _place: Place) -> Outcome {
      open_next().await;
      Outcome::None
   }

   async fn ui_event(tag: Hook, event: UiEvent, _place: Place) {
      if tag == Hook::Shortcut && matches!(event, UiEvent::Press) {
         open_next().await;
      }
   }

   async fn setting_changed(key: OptionsKey, options: Options) {
      match key {
         OptionsKey::Shortcut => sync_shortcut(options.shortcut),
         OptionsKey::Order => {
            STATE.with_borrow_mut(|state| {
               state.order = options.order;
               state.visited.clear();
            });
         },
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_unanswered_chats_wait_and_cycle() {
      let people = HashMap::from([(10, 1), (20, 2), (30, 3), (40, 4)]);
      let last = [(10, 500, Some(1)), (20, 300, Some(2)), (30, 400, Some(9)), (40, 100, Some(4))];
      let blocked = HashSet::from([4]);
      let waiting = waiting_list(&people, &last, 9, &blocked, Order::Oldest);
      assert_eq!(waiting.iter().map(|w| w.channel).collect::<Vec<_>>(), vec![20, 10]);
      let mut visited = HashSet::new();
      assert_eq!(choose(&waiting, None, &mut visited).map(|w| w.channel), Some(20));
      assert_eq!(choose(&waiting, Some(20), &mut visited).map(|w| w.channel), Some(10));
      assert_eq!(choose(&waiting, Some(10), &mut visited).map(|w| w.channel), Some(20));
      assert_eq!(choose(&waiting, Some(20), &mut HashSet::new()).map(|w| w.channel), Some(10));
   }

   #[test]
   fn wait_times_read_naturally() {
      assert_eq!(waited(30_000), "1 min");
      assert_eq!(waited(3 * HOUR_MS + 5), "3 h");
      assert_eq!(waited(3 * DAY_MS), "3 days");
   }
}
