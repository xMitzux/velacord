mod cache;
mod opts;
mod voice;

use std::{
   cell::RefCell,
   collections::HashSet,
};

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::current_user,
   log::{
      Level,
      write,
   },
   settings::{
      Value as SettingValue,
      define,
   },
   ui::notify,
};

const HOOK_VOICE: u32 = 1;
const HOOK_FRIENDS: u32 = 2;
const NAMES_SHOWN: usize = 4;

#[derive(Clone, Copy)]
struct Options {
   summary:  bool,
   strangers: bool,
}

#[derive(Default)]
struct State {
   hooks:    Vec<Subscription>,
   options:  Option<Options>,
   friends:  HashSet<u64>,
   warned:   HashSet<u64>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load_options() -> Options {
   Options {
      summary:   opts::flag("summary", true),
      strangers: opts::flag("strangers", true),
   }
}

fn options() -> Options {
   STATE.with_borrow_mut(|state| *state.options.get_or_insert_with(load_options))
}

async fn names(users: &[u64]) -> String {
   let mut names = Vec::new();
   for user in users.iter().take(NAMES_SHOWN) {
      names.push(cache::user_name(*user).await);
   }
   let more = users.len().saturating_sub(NAMES_SHOWN);
   let mut text = names.join(", ");
   if more > 0 {
      text.push_str(&format!(" and {more} more"));
   }
   text
}

async fn went_live(me: u64, mine: voice::Voice) {
   let friends = STATE.with_borrow(|state| state.friends.clone());
   let others = voice::in_channel(mine.channel)
      .into_iter()
      .map(|(user, _)| user)
      .filter(|user| *user != me)
      .collect::<Vec<_>>();
   let strangers = others.iter().copied().filter(|user| !friends.contains(user)).collect::<Vec<_>>();
   STATE.with_borrow_mut(|state| state.warned = strangers.iter().copied().collect());
   if !options().summary {
      return;
   }
   let place = cache::place_label(mine.channel, mine.guild).await;
   let body = if others.is_empty() {
      "Nobody else is in the channel yet.".to_owned()
   } else if strangers.is_empty() {
      format!(
         "{} can watch, all of them your friends.",
         cache::plural(others.len() as u64, "person", "people")
      )
   } else {
      format!(
         "{} can watch. Not your friends: {}.",
         cache::plural(others.len() as u64, "person", "people"),
         names(&strangers).await
      )
   };
   notify(&format!("You are live in {place}"), Some(&body), false);
}

async fn stranger_joined(user: u64, mine: voice::Voice) {
   if !options().strangers {
      return;
   }
   let fresh = STATE.with_borrow_mut(|state| !state.friends.contains(&user) && state.warned.insert(user));
   if !fresh {
      return;
   }
   let name = cache::user_name(user).await;
   let place = cache::place_label(mine.channel, mine.guild).await;
   notify(
      &format!("{name} joined while you are live"),
      Some(&format!("{name} isn't your friend and can now see what you share in {place}.")),
      false,
   );
}

async fn on_changes(changes: Vec<voice::Change>, me: u64) {
   for change in &changes {
      if change.user == me && change.started_stream() && !change.seeding
         && let Some(after) = change.after
      {
         went_live(me, after).await;
      }
   }
   let Some(mine) = voice::of(me).filter(|voice| voice.stream) else {
      return;
   };
   for change in changes {
      if change.user != me && !change.seeding && change.joined() == Some(mine.channel) {
         stranger_joined(change.user, mine).await;
      }
   }
}

struct StreamAudienceCheck;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "When you go live, tells you who can watch and which of them aren't your friends, and warns you when a stranger joins while you share your screen",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StreamAudienceCheck {
   async fn init() -> Result<(), String> {
      define(&[
         opts::switch(
            "summary",
            "Who can watch when I go live",
            "Tell me who is in the channel the moment I start sharing my screen",
            true,
         ),
         opts::switch(
            "strangers",
            "Warn about strangers",
            "Tell me when someone who isn't my friend joins while I share my screen",
            true,
         ),
      ]);
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for event in voice::EVENTS {
         match subscribe(HOOK_VOICE, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => write(Level::Info, &format!("{event} is not followed: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("This Discord version doesn't share voice updates with plugins".to_owned());
      }
      for event in ["RELATIONSHIP_ADD", "RELATIONSHIP_REMOVE"] {
         if let Ok(hook) = subscribe(HOOK_FRIENDS, event, all) {
            hooks.push(hook);
         }
      }
      let friends = cache::friends().await.unwrap_or_default();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.options = Some(load_options());
         state.friends = friends;
      });
      Ok(())
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      if tag == HOOK_FRIENDS {
         if let Some(friends) = cache::friends().await {
            STATE.with_borrow_mut(|state| state.friends = friends);
         }
         return;
      }
      let Some(me) = current_user() else {
         return;
      };
      let changes = voice::net(voice::handle(&payload.event(), &payload.json()));
      if !changes.is_empty() {
         on_changes(changes, me).await;
      }
   }

   async fn setting_changed(_key: String, _value: SettingValue) {
      STATE.with_borrow_mut(|state| state.options = Some(load_options()));
   }
}
