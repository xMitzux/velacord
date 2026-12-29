use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
   },
};

use velacord_sdk::{
   Icon,
   Tree,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   menus::{
      self,
      Choice,
      Entry,
      On,
      Row,
   },
   past::{
      self,
      Cell,
   },
   screen,
   store,
};

const ALWAYS_KEY: &str = "always";
const CALL_UPDATE: &str = "CALL_UPDATE";
const FOR_NOW: u32 = 0;
const ALWAYS: u32 = 1;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   CallCreate,
   CallUpdate,
   Menu,
}

#[derive(Default)]
struct State {
   always:  BTreeSet<u64>,
   for_now: BTreeSet<u64>,
   dms:     HashMap<u64, u64>,
   ringing: HashMap<u64, String>,
   hooks:   Vec<Listener>,
   menu:    Option<Entry>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load_always() -> BTreeSet<u64> {
   store::load::<Tree>(ALWAYS_KEY)
      .map(|list| list.items().iter().filter_map(Tree::as_id).collect())
      .unwrap_or_default()
}

fn save_always(always: &BTreeSet<u64>) {
   let list = always
      .iter()
      .map(|id| format!("\"{id}\""))
      .collect::<Vec<_>>()
      .join(",");
   if let Err(err) = store::write(ALWAYS_KEY, &format!("[{list}]")) {
      app::warn(&format!("saving ignored calls: {err:?}"));
   }
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

async fn load_dms() {
   let Ok(rows) = past::ask(
      "SELECT CAST(v AS TEXT) FROM channels WHERE k LIKE '00000000000000000000:%' AND json_extract(CAST(v AS TEXT), '$.type') = 1"
         .to_owned(),
      Vec::new(),
   )
   .await
   else {
      return;
   };
   let found = rows
      .rows
      .iter()
      .filter_map(|row| {
         let channel = Tree::parse(&text_of(row.first())?)?;
         let id = channel.id("id")?;
         let user = channel.at("recipient_ids")?.items().first()?.as_id()?;
         Some((user, id))
      })
      .collect::<HashMap<_, _>>();
   STATE.with_borrow_mut(|state| state.dms.extend(found));
}

async fn dm_of(user: u64) -> Option<u64> {
   if let Some(channel) = STATE.with_borrow(|state| state.dms.get(&user).copied()) {
      return Some(channel);
   }
   load_dms().await;
   STATE.with_borrow(|state| state.dms.get(&user).copied())
}

fn ignored(channel: u64) -> bool {
   STATE.with_borrow(|state| state.always.contains(&channel) || state.for_now.contains(&channel))
}

fn silence(call: &Tree, me: u64) -> bool {
   let Some(ringing) = call.at("ringing") else {
      return false;
   };
   let ids = ringing.items();
   let kept = ids
      .iter()
      .filter(|id| id.as_id() != Some(me))
      .map(|it| it.json(false))
      .collect::<Vec<_>>();
   if kept.len() == ids.len() {
      return false;
   }
   call.change("ringing", &format!("[{}]", kept.join(",")))
}

fn stop_ringing_now(channel: u64) {
   let Some(me) = app::me() else {
      return;
   };
   let Some(last) = STATE.with_borrow(|state| state.ringing.get(&channel).cloned()) else {
      return;
   };
   let Some(call) = Tree::parse(&last) else {
      return;
   };
   if silence(&call, me) && events::feed(CALL_UPDATE, &call.json(false)).is_err() {
      app::note("the ringing call could not be quieted");
   }
}

const fn label(slot: u32, on: bool) -> &'static str {
   match (slot, on) {
      (FOR_NOW, false) => "Ignore their calls until restart",
      (FOR_NOW, true) => "Stop ignoring their calls for now",
      (_, false) => "Always ignore their calls",
      (_, true) => "Stop always ignoring their calls",
   }
}

fn choices(for_now: bool, always: bool) -> Vec<Choice> {
   vec![
      Choice {
         label:  label(FOR_NOW, for_now).to_owned(),
         icon:   None,
         danger: false,
      },
      Choice {
         label:  label(ALWAYS, always).to_owned(),
         icon:   None,
         danger: false,
      },
   ]
}

struct IgnoreCalls;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Silences ringing from people you pick, without ignoring or blocking them",
   version: "1.0.2",
   warning: "Saves the IDs of the chats whose calls you silence on this PC",
   author: "Velacord",
)]
impl Plugin for IgnoreCalls {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = vec![
         events::listen_first(Hook::CallCreate, Event::CallCreate, all)
            .map_err(|err| format!("no call events: {err:?}"))?,
      ];
      match events::listen_first(Hook::CallUpdate, CALL_UPDATE, all) {
         Ok(hook) => hooks.push(hook),
         Err(err) => app::note(&format!("call updates are not filtered: {err:?}")),
      }
      let menu = menus::add(Hook::Menu, On::Person, &Row {
         face:       Choice {
            label:  "Ignore calls".to_owned(),
            icon:   Some(Icon::Named("PhoneHangUp".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   choices(false, false),
      })
      .map_err(|err| format!("no menu row on people: {}", err.name()))?;
      let always = load_always();
      STATE.with_borrow_mut(|state| {
         state.always = always;
         state.hooks = hooks;
         state.menu = Some(menu);
      });
      load_dms().await;
      Ok(())
   }

   fn passes(_tag: Hook, payload: &Heard) -> bool {
      let Some(channel) = payload.channel().or_else(|| payload.id("channel_id")) else {
         return true;
      };
      STATE.with_borrow_mut(|state| state.ringing.insert(channel, payload.json(false)));
      let Some(me) = app::me() else {
         return true;
      };
      if ignored(channel) {
         silence(payload, me);
      }
      true
   }

   fn row_fits(_tag: Hook, _target: On, id: u64) -> bool {
      Some(id) != app::me()
   }

   fn row_children(_tag: Hook, _target: On, id: u64) -> Vec<Choice> {
      let (for_now, always) = STATE.with_borrow(|state| {
         state.dms.get(&id).map_or((false, false), |channel| {
            (
               state.for_now.contains(channel),
               state.always.contains(channel),
            )
         })
      });
      choices(for_now, always)
   }

   async fn row_chosen(_tag: Hook, child: Option<u32>, _target: On, id: u64) {
      let Some(channel) = dm_of(id).await else {
         screen::toast("Open a DM with this person once, then try again");
         return;
      };
      let slot = child.unwrap_or(FOR_NOW);
      let now_on = STATE.with_borrow_mut(|state| {
         let list = if slot == ALWAYS {
            &mut state.always
         } else {
            &mut state.for_now
         };
         let on = if list.remove(&channel) {
            false
         } else {
            list.insert(channel);
            true
         };
         if slot == ALWAYS {
            save_always(&state.always);
         }
         on
      });
      if now_on {
         stop_ringing_now(channel);
      }
      screen::toast(match (slot == ALWAYS, now_on) {
         (false, true) => "Their calls won't ring until you restart Discord",
         (false, false) => "Their calls will ring again",
         (true, true) => "Their calls won't ring anymore",
         (true, false) => "Their calls will ring again",
      });
   }
}
