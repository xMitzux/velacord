use std::{
   cell::RefCell,
   collections::BTreeSet,
};

use velacord::plugin::{
   json::Value,
   lists::{
      Rules,
      SideList,
      abilities,
      rules_for,
   },
   log::{
      Level,
      write,
   },
   settings::{
      Kind,
      Spec,
      define,
   },
   storage,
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

const STORED: &str = "hidden";
const SHOW_ALL: &str = "showAll";

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Hide,
   Show,
}

#[derive(Default)]
struct State {
   hidden: BTreeSet<u64>,
   rules:  Option<Rules>,
   menus:  Vec<Action>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load() -> BTreeSet<u64> {
   storage::get(STORED)
      .and_then(|text| Value::parse(&text))
      .map(|list| list.items().iter().filter_map(Value::unsigned).collect())
      .unwrap_or_default()
}

fn save(hidden: &BTreeSet<u64>) -> bool {
   let list = hidden
      .iter()
      .map(|id| format!("\"{id}\""))
      .collect::<Vec<_>>()
      .join(",");
   match storage::set(STORED, &format!("[{list}]")) {
      Ok(()) => true,
      Err(err) => {
         write(Level::Warn, &format!("saving hidden servers: {}", err.name()));
         false
      },
   }
}

fn apply() -> bool {
   STATE.with_borrow(|state| {
      let Some(rules) = state.rules.as_ref() else {
         return false;
      };
      let ids = state.hidden.iter().copied().collect::<Vec<_>>();
      match rules.hide(&ids) {
         Ok(()) => true,
         Err(err) => {
            write(Level::Warn, &format!("hiding servers: {}", err.name()));
            false
         },
      }
   })
}

fn change(id: u64, hide: bool) {
   let saved = STATE.with_borrow_mut(|state| {
      let changed = if hide {
         state.hidden.insert(id)
      } else {
         state.hidden.remove(&id)
      };
      !changed || save(&state.hidden)
   });
   if !saved {
      toast("Could not save that change, please try again");
      return;
   }
   if !apply() {
      toast("Discord did not let Velacord change the server list");
      return;
   }
   toast(if hide {
      "Server hidden. Bring it back in the plugin settings"
   } else {
      "Server is back in your server list"
   });
}

fn row(label: &str, icon: Option<Icon>) -> MenuAction {
   MenuAction {
      row:         Choice {
         label: label.to_owned(),
         icon,
         danger: false,
      },
      priority:    0,
      conditional: true,
      children:    Vec::new(),
   }
}

fn define_settings() {
   define(&[Spec {
      key:         SHOW_ALL.to_owned(),
      title:       "Show all hidden servers".to_owned(),
      description: Some("Puts every server you hid back into the server list".to_owned()),
      kind:        Kind::Button(None),
   }]);
}

struct HideServers;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [],
   tags: Hook,
   description: "Hide servers from your server list with a right click",
   version: "1.0.1",
   warning: "Saves the IDs of the servers you hide on this PC",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for HideServers {
   async fn init() -> Result<(), String> {
      define_settings();
      if !abilities(SideList::Servers).hide {
         write(Level::Info, "this Discord build cannot hide servers");
         return Ok(());
      }
      let list_rules = rules_for(SideList::Servers).map_err(|err| err.name().to_owned())?;
      let menus = [
         (Hook::Hide, row("Hide server", Some(Icon::Mana("EyeSlash".to_owned())))),
         (Hook::Show, row("Show server again", Some(Icon::Mana("Eye".to_owned())))),
      ]
      .into_iter()
      .filter_map(|(hook, action)| {
         add_menu_action(hook.into(), MenuTarget::Guild, &action)
            .inspect_err(|err| write(Level::Info, &format!("no server menu row: {}", err.name())))
            .ok()
      })
      .collect();
      STATE.with_borrow_mut(|state| {
         state.hidden = load();
         state.rules = Some(list_rules);
         state.menus = menus;
      });
      apply();
      Ok(())
   }

   fn menu_action_visible(tag: Hook, target: MenuTarget, id: u64) -> bool {
      if target != MenuTarget::Guild {
         return false;
      }
      let hidden = STATE.with_borrow(|state| state.hidden.contains(&id));
      match tag {
         Hook::Hide => !hidden,
         Hook::Show => hidden,
      }
   }

   async fn menu_action(tag: Hook, _child: Option<u32>, target: MenuTarget, id: u64) {
      if target == MenuTarget::Guild {
         change(id, tag == Hook::Hide);
      }
   }

   async fn setting_pressed(key: String) {
      if key != SHOW_ALL {
         return;
      }
      let count = STATE.with_borrow(|state| state.hidden.len());
      if count == 0 {
         toast("No servers are hidden");
         return;
      }
      let saved = STATE.with_borrow_mut(|state| {
         state.hidden.clear();
         save(&state.hidden)
      });
      if saved && apply() {
         toast("All hidden servers are back");
      } else {
         toast("Could not show the hidden servers, please try again");
      }
   }
}
