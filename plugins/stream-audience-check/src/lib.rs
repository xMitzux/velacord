mod opts;

use std::collections::HashSet;

use velacord_sdk::{
   app,
   events,
   events::Heard,
   names,
   options,
   options::OptionRow,
   screen,
   screen::Note,
   voice,
   wording,
};

const HOOK_VOICE: u32 = 1;
const HOOK_FRIENDS: u32 = 2;
const NAMES_SHOWN: usize = 4;

#[derive(Clone, Copy)]
struct Options {
   summary:   bool,
   strangers: bool,
}

#[derive(Default)]
struct State {
   options: Option<Options>,
   friends: HashSet<u64>,
   warned:  HashSet<u64>,
}

velacord_sdk::memory! {
   STATE: State;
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
      names.push(names::person(*user).await);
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
   let strangers = others
      .iter()
      .copied()
      .filter(|user| !friends.contains(user))
      .collect::<Vec<_>>();
   STATE.with_borrow_mut(|state| state.warned = strangers.iter().copied().collect());
   if !options().summary {
      return;
   }
   let place = names::place(mine.channel, mine.guild).await;
   let body = if others.is_empty() {
      "Nobody else is in the channel yet.".to_owned()
   } else if strangers.is_empty() {
      format!(
         "{} can watch, all of them your friends.",
         wording::count(others.len() as u64, "person", "people")
      )
   } else {
      format!(
         "{} can watch. Not your friends: {}.",
         wording::count(others.len() as u64, "person", "people"),
         names(&strangers).await
      )
   };
   screen::notify(&Note::new(&format!("You are live in {place}"), &body));
}

async fn stranger_joined(user: u64, mine: voice::Voice) {
   if !options().strangers {
      return;
   }
   let fresh =
      STATE.with_borrow_mut(|state| !state.friends.contains(&user) && state.warned.insert(user));
   if !fresh {
      return;
   }
   let name = names::person(user).await;
   let place = names::place(mine.channel, mine.guild).await;
   screen::notify(&Note::new(
      &format!("{name} joined while you are live"),
      &format!("{name} isn't your friend and can now see what you share in {place}."),
   ));
}

async fn on_changes(changes: Vec<voice::Change>, me: u64) {
   for change in &changes {
      if change.user == me
         && change.started_stream()
         && !change.seeding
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
   description: "When you go live, tells you who can watch and which of them aren't your friends, and warns you when a stranger joins while you share your screen",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for StreamAudienceCheck {
   async fn start() -> Result<(), String> {
      options::show(&[
         OptionRow::switch(
            [
               "summary",
               "Who can watch when I go live",
               "Tell me who is in the channel the moment I start sharing my screen",
            ],
            true,
         ),
         OptionRow::switch(
            [
               "strangers",
               "Warn about strangers",
               "Tell me when someone who isn't my friend joins while I share my screen",
            ],
            true,
         ),
      ]);
      if !events::watch(voice::EVENTS.map(|event| (HOOK_VOICE, event))) {
         return Err("This Discord version doesn't share voice updates with plugins".to_owned());
      }
      events::watch([
         (HOOK_FRIENDS, "RELATIONSHIP_ADD"),
         (HOOK_FRIENDS, "RELATIONSHIP_REMOVE"),
      ]);
      let friends = names::friends().await.unwrap_or_default();
      STATE.with_borrow_mut(|state| {
         state.options = Some(load_options());
         state.friends = friends;
      });
      Ok(())
   }

   async fn heard(tag: u32, payload: &Heard) {
      if tag == HOOK_FRIENDS {
         if let Some(friends) = names::friends().await {
            STATE.with_borrow_mut(|state| state.friends = friends);
         }
         return;
      }
      let Some(me) = app::me() else {
         return;
      };
      let changes = voice::net(voice::handle(&payload.name, payload));
      if !changes.is_empty() {
         on_changes(changes, me).await;
      }
   }

   async fn changed(_key: String, _value: options::Value) {
      STATE.with_borrow_mut(|state| state.options = Some(load_options()));
   }
}
