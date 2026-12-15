use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
   },
};

use exports::velacord::plugin::rewrite_handler::Verdict;
use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   host::current_user,
   json::Value,
   log::{
      Level,
      write,
   },
   rewrite::{
      enqueue,
      intercept,
      set_raw_json,
   },
   storage,
   stores::{
      Cell,
      sql,
   },
   types::Icon,
   ui::{
      Action,
      Choice,
      MenuAction,
      MenuTarget,
      add_menu_action,
      toast,
   },
};
use velacord_sdk::Event;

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
   always:   BTreeSet<u64>,
   for_now:  BTreeSet<u64>,
   dms:      HashMap<u64, u64>,
   ringing:  HashMap<u64, String>,
   hooks:    Vec<Subscription>,
   menu:     Option<Action>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load_always() -> BTreeSet<u64> {
   storage::get(ALWAYS_KEY)
      .and_then(|text| Value::parse(&text))
      .map(|list| list.items().iter().filter_map(Value::unsigned).collect())
      .unwrap_or_default()
}

fn save_always(always: &BTreeSet<u64>) {
   let list = always.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(",");
   if let Err(err) = storage::set(ALWAYS_KEY, &format!("[{list}]")) {
      write(Level::Warn, &format!("saving ignored calls: {err:?}"));
   }
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

async fn load_dms() {
   let Ok(rows) = sql(
      "SELECT CAST(v AS TEXT) FROM channels WHERE k LIKE '00000000000000000000:%' \
       AND json_extract(CAST(v AS TEXT), '$.type') = 1"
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
         let channel = Value::parse(&text_of(row.first())?)?;
         let id = channel.get("id")?.unsigned()?;
         let user = channel.get("recipient_ids")?.items().first()?.unsigned()?;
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

fn silence(call: &Value, me: u64) -> bool {
   let Some(ringing) = call.get("ringing") else {
      return false;
   };
   let ids = ringing.items();
   let kept = ids
      .iter()
      .filter(|id| id.unsigned() != Some(me))
      .map(Value::to_text)
      .collect::<Vec<_>>();
   if kept.len() == ids.len() {
      return false;
   }
   call.set("ringing", &format!("[{}]", kept.join(",")))
}

fn stop_ringing_now(channel: u64) {
   let Some(me) = current_user() else {
      return;
   };
   let Some(last) = STATE.with_borrow(|state| state.ringing.get(&channel).cloned()) else {
      return;
   };
   let Some(call) = Value::parse(&last) else {
      return;
   };
   if silence(&call, me) && enqueue(CALL_UPDATE, &call.to_text()).is_err() {
      write(Level::Info, "the ringing call could not be quieted");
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
   grants: [rewrite],
   tags: Hook,
   description: "Silences ringing from people you pick, without ignoring or blocking them",
   version: "1.0.2",
   warning: "Saves the IDs of the chats whose calls you silence on this PC",
   author: "Velacord",
)]
impl Plugin for IgnoreCalls {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![
         intercept(Hook::CallCreate.into(), Event::CallCreate.name(), all)
            .map_err(|err| format!("no call events: {err:?}"))?,
      ];
      match intercept(Hook::CallUpdate.into(), CALL_UPDATE, all) {
         Ok(hook) => hooks.push(hook),
         Err(err) => write(Level::Info, &format!("call updates are not filtered: {err:?}")),
      }
      let menu = add_menu_action(Hook::Menu.into(), MenuTarget::User, &MenuAction {
         row:         Choice {
            label:  "Ignore calls".to_owned(),
            icon:   Some(Icon::Mana("PhoneHangUp".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    choices(false, false),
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

   fn rewrite(_tag: Hook, payload: &Payload) -> Verdict {
      let call = payload.json();
      let Some(channel) = payload
         .channel()
         .or_else(|| call.get("channel_id").and_then(|id| id.unsigned()))
      else {
         return Verdict::Keep;
      };
      STATE.with_borrow_mut(|state| state.ringing.insert(channel, call.to_text()));
      let Some(me) = current_user() else {
         return Verdict::Keep;
      };
      if ignored(channel) && silence(&call, me) {
         let _ = set_raw_json(payload, &call.to_text());
      }
      Verdict::Keep
   }

   fn menu_action_visible(_tag: Hook, _target: MenuTarget, id: u64) -> bool {
      Some(id) != current_user()
   }

   fn menu_children(_tag: Hook, _target: MenuTarget, id: u64) -> Vec<Choice> {
      let (for_now, always) = STATE.with_borrow(|state| {
         state.dms.get(&id).map_or((false, false), |channel| {
            (state.for_now.contains(channel), state.always.contains(channel))
         })
      });
      choices(for_now, always)
   }

   async fn menu_action(_tag: Hook, child: Option<u32>, _target: MenuTarget, id: u64) {
      let Some(channel) = dm_of(id).await else {
         toast("Open a DM with this person once, then try again");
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
      toast(match (slot == ALWAYS, now_on) {
         (false, true) => "Their calls won't ring until you restart Discord",
         (false, false) => "Their calls will ring again",
         (true, true) => "Their calls won't ring anymore",
         (true, false) => "Their calls will ring again",
      });
   }
}
