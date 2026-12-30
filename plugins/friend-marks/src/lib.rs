use std::collections::BTreeMap;

use velacord_sdk::{
   app,
   events,
   events::{
      Event,
      Heard,
   },
   lists,
   lists::{
      Label,
      RuleSet,
      Which,
   },
   names,
};

const FRIEND: u64 = 1;
const REQUEST_CAME_IN: u64 = 3;
const REQUEST_GREY: u32 = 0xFFB5_BAC1;
const MOST_MARKS: usize = 5_000;

impl Tint {
   const fn argb(self) -> u32 {
      match self {
         Self::Gold => 0xFFF1_C40F,
         Self::Pink => 0xFFEB_459E,
         Self::Blue => 0xFF58_65F2,
         Self::Green => 0xFF2E_CC71,
         Self::Purple => 0xFF9B_59B6,
      }
   }
}

velacord_sdk::options! {
   color = one_of Tint {
      *Gold "Gold",
      Pink "Pink",
      Blue "Blue",
      Green "Green",
      Purple "Purple",
   },
      "Star color",
      "The color of the star next to your friends";

   requests = switch(off),
      "Also mark friend requests",
      "Show wants to be friends next to people who sent you a friend request";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Ready,
   Added,
   Changed,
   Removed,
}

#[derive(Default)]
struct State {
   kinds:    BTreeMap<u64, u64>,
   color:    u32,
   requests: bool,
   rules:    Option<RuleSet>,
   shown:    Vec<(u64, String, u32)>,
}

velacord_sdk::memory! {
   STATE: State;
}

async fn relationships() -> BTreeMap<u64, u64> {
   let ties = names::ties().await.unwrap_or_default().into_iter();
   ties
      .filter_map(|tie| Some((tie.user, tie.kind.try_into().ok()?)))
      .collect()
}

fn publish() {
   STATE.with_borrow_mut(|state| {
      let Some(rules) = state.rules.as_ref() else {
         return;
      };
      let wanted = state
         .kinds
         .iter()
         .filter_map(|(user, kind)| {
            match *kind {
               FRIEND => Some((*user, "★".to_owned(), state.color)),
               REQUEST_CAME_IN if state.requests => {
                  Some((*user, "wants to be friends".to_owned(), REQUEST_GREY))
               },
               _ => None,
            }
         })
         .take(MOST_MARKS)
         .collect::<Vec<_>>();
      if wanted == state.shown {
         return;
      }
      let marks = wanted
         .iter()
         .map(|(user, text, color)| {
            Label {
               about: *user,
               text:  text.clone(),
               color: Some(*color),
            }
         })
         .collect::<Vec<_>>();
      match rules.label(&marks) {
         Ok(()) => state.shown = wanted,
         Err(err) => app::warn(&format!("marking friends: {}", err.name())),
      }
   });
}

async fn reload() {
   let kinds = relationships().await;
   STATE.with_borrow_mut(|state| state.kinds = kinds);
   publish();
}

fn relation(payload: &Heard, removed: bool) {
   let json = payload;
   let Some(user) = json.id("id") else {
      return;
   };
   let kind = json.id("type");
   STATE.with_borrow_mut(|state| {
      match (removed, kind) {
         (true, _) => {
            state.kinds.remove(&user);
         },
         (false, Some(kind)) => {
            state.kinds.insert(user, kind);
         },
         (false, None) => {},
      }
   });
   publish();
}

fn take_options(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.color = options.color.argb();
      state.requests = options.requests;
   });
}

struct FriendMarks;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   tags: Hook,
   description: "Puts a star next to your friends in server member lists so you spot them quickly",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FriendMarks {
   async fn start() -> Result<(), String> {
      if !lists::powers(Which::Members).mark {
         app::note("this Discord build cannot label the member list");
         return Ok(());
      }
      let list_rules = lists::rules(Which::Members).map_err(|err| err.name().to_owned())?;
      events::watch([
         (Hook::Ready, Event::Ready),
         (Hook::Added, Event::RelationshipAdd),
         (Hook::Changed, Event::RelationshipUpdate),
         (Hook::Removed, Event::RelationshipRemove),
      ]);
      take_options(&Options::load());
      STATE.with_borrow_mut(|state| {
         state.rules = Some(list_rules);
         state.shown.clear();
      });
      reload().await;
      Ok(())
   }

   async fn changed(_key: OptionsKey, options: Options) {
      take_options(&options);
      publish();
   }

   async fn heard(tag: Hook, payload: &Heard) {
      match tag {
         Hook::Ready => reload().await,
         Hook::Added | Hook::Changed => relation(payload, false),
         Hook::Removed => relation(payload, true),
      }
   }
}
