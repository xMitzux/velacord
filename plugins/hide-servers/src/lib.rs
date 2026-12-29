use std::{
   cell::RefCell,
   collections::BTreeSet,
};

use velacord_sdk::{
   Icon,
   Tree,
   app,
   lists::{
      self,
      RuleSet,
      Which,
   },
   menus::{
      self,
      Choice,
      Entry,
      On,
      Row,
   },
   options::{
      self,
      Control,
      OptionRow,
   },
   screen,
   store,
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
   rules:  Option<RuleSet>,
   menus:  Vec<Entry>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load() -> BTreeSet<u64> {
   store::load::<Tree>(STORED)
      .map(|list| list.items().iter().filter_map(Tree::as_id).collect())
      .unwrap_or_default()
}

fn save(hidden: &BTreeSet<u64>) -> bool {
   let list = hidden
      .iter()
      .map(|id| format!("\"{id}\""))
      .collect::<Vec<_>>()
      .join(",");
   match store::write(STORED, &format!("[{list}]")) {
      Ok(()) => true,
      Err(err) => {
         app::warn(&format!("saving hidden servers: {}", err.name()));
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
            app::warn(&format!("hiding servers: {}", err.name()));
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
      screen::toast("Could not save that change, please try again");
      return;
   }
   if !apply() {
      screen::toast("Discord did not let Velacord change the server list");
      return;
   }
   screen::toast(if hide {
      "Server hidden. Bring it back in the plugin settings"
   } else {
      "Server is back in your server list"
   });
}

fn row(label: &str, icon: Option<Icon>) -> Row {
   Row {
      face:       Choice {
         label: label.to_owned(),
         icon,
         danger: false,
      },
      order:      0,
      asks_first: true,
      children:   Vec::new(),
   }
}

fn define_settings() {
   options::show(&[OptionRow {
      key:     SHOW_ALL.to_owned(),
      title:   "Show all hidden servers".to_owned(),
      about:   Some("Puts every server you hid back into the server list".to_owned()),
      control: Control::Button(None),
   }]);
}

struct HideServers;

#[velacord_sdk::plugin(
   platform: "desktop",
   tags: Hook,
   description: "Hide servers from your server list with a right click",
   version: "1.0.1",
   warning: "Saves the IDs of the servers you hide on this PC",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for HideServers {
   async fn start() -> Result<(), String> {
      define_settings();
      if !lists::powers(Which::Servers).hide {
         app::note("this Discord build cannot hide servers");
         return Ok(());
      }
      let list_rules = lists::rules(Which::Servers).map_err(|err| err.name().to_owned())?;
      let menus = [
         (
            Hook::Hide,
            row("Hide server", Some(Icon::Named("EyeSlash".to_owned()))),
         ),
         (
            Hook::Show,
            row("Show server again", Some(Icon::Named("Eye".to_owned()))),
         ),
      ]
      .into_iter()
      .filter_map(|(hook, action)| {
         menus::add(hook, On::Guild, &action)
            .inspect_err(|err| app::note(&format!("no server menu row: {}", err.name())))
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

   fn row_fits(tag: Hook, target: On, id: u64) -> bool {
      if target != On::Guild {
         return false;
      }
      let hidden = STATE.with_borrow(|state| state.hidden.contains(&id));
      match tag {
         Hook::Hide => !hidden,
         Hook::Show => hidden,
      }
   }

   async fn row_chosen(tag: Hook, _child: Option<u32>, target: On, id: u64) {
      if target == On::Guild {
         change(id, tag == Hook::Hide);
      }
   }

   async fn pressed(key: String) {
      if key != SHOW_ALL {
         return;
      }
      let count = STATE.with_borrow(|state| state.hidden.len());
      if count == 0 {
         screen::toast("No servers are hidden");
         return;
      }
      let saved = STATE.with_borrow_mut(|state| {
         state.hidden.clear();
         save(&state.hidden)
      });
      if saved && apply() {
         screen::toast("All hidden servers are back");
      } else {
         screen::toast("Could not show the hidden servers, please try again");
      }
   }
}
