mod access;
mod chase;

use std::cell::RefCell;

use access::Door;
use chase::{
   Chase,
   Next,
   Pace,
   Spot,
   Voices,
};
use velacord_sdk::{
   Icon,
   Tree,
   Trouble,
   app,
   calls,
   data,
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
   screen::{
      self,
      Panel,
      PanelButton,
      UserPanel,
   },
   view,
};

const SETTLE_MS: u32 = 1_500;
const ARRIVE_MS: u32 = 8_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Voice,
   Batch,
   Passive,
   Ready,
   Seed,
   GuildGone,
   Follow,
   Stop,
   Settle,
   Now,
}

#[derive(Default)]
struct State {
   hooks:  Vec<Listener>,
   menus:  Vec<Entry>,
   voices: Voices,
   chase:  Option<Chase>,
   panel:  Option<UserPanel>,
   rounds: u64,
}

struct Placed {
   user:    u64,
   guild:   Option<u64>,
   channel: Option<u64>,
}

enum Step {
   Go(Spot, usize),
   Busy(Spot, usize),
   Wait(u32),
   TooMany,
   Nothing,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn id(json: &Tree, key: &str) -> Option<u64> {
   json.field(key)?.as_id()
}

fn collect(json: &Tree, guild: Option<u64>, found: &mut Vec<Placed>) {
   match json.sort() {
      data::Kind::List => {
         for item in json.items() {
            collect(&item, guild, found);
         }
      },
      data::Kind::Object => {
         let guild = id(json, "guild_id").or(guild);
         if let Some(user) = id(json, "user_id") {
            found.push(Placed {
               user,
               guild,
               channel: id(json, "channel_id"),
            });
            return;
         }
         if let Some(states) = json.at("voice_states") {
            collect(&states, id(json, "id").or(guild), found);
         }
         if let Some(guilds) = json.at("guilds") {
            collect(&guilds, None, found);
         }
      },
      _ => {},
   }
}

fn placed_in(json: &Tree) -> Vec<Placed> {
   let mut found = Vec::new();
   collect(json, None, &mut found);
   found
}

fn seed(json: &Tree) {
   let me = app::me();
   let redraw = STATE.with_borrow_mut(|state| {
      for placed in placed_in(json) {
         state
            .voices
            .place(placed.user, placed.guild, placed.channel);
      }
      let (Some(me), Some(chase)) = (me, &mut state.chase) else {
         return false;
      };
      let paused = chase.paused();
      chase.meet(me, &state.voices);
      chase.paused() != paused
   });
   if redraw {
      draw();
   }
}

fn learn(placed: &Placed) {
   let me = app::me();
   let at = app::clock();
   let changed = STATE.with_borrow_mut(|state| {
      let moved = state
         .voices
         .place(placed.user, placed.guild, placed.channel)?;
      let chase = state.chase.as_mut()?;
      let paused = chase.paused();
      let mut look = None;
      if placed.user == chase.who && chase.they_moved(moved, at) {
         state.rounds += 1;
         chase.round = state.rounds;
         look = Some(chase.round);
      }
      if Some(placed.user) == me {
         chase.i_moved(moved, state.voices.of(chase.who));
      }
      if let Some(me) = me {
         chase.meet(me, &state.voices);
      }
      Some((look, chase.paused() != paused))
   });
   let Some((look, redraw)) = changed else {
      return;
   };
   if let Some(round) = look {
      app::later(Hook::Settle, round);
   }
   if redraw {
      draw();
   }
}

fn panel(chase: &Chase) -> Panel {
   let subtitle = if chase.paused() {
      "Paused until they join again"
   } else {
      "You join voice when they do"
   };
   Panel {
      picture:  None,
      title:    format!("Following {}", chase.name),
      subtitle: subtitle.to_owned(),
      bar:      None,
      buttons:  vec![PanelButton {
         tag:    Hook::Stop.into(),
         label:  "Stop following".to_owned(),
         icon:   None,
         active: false,
      }],
   }
}

fn draw() {
   STATE.with_borrow(|state| {
      if let (Some(shown), Some(chase)) = (&state.panel, &state.chase) {
         shown.show(Some(&panel(chase)));
      }
   });
}

fn end() -> Option<String> {
   STATE.with_borrow_mut(|state| {
      state.panel = None;
      state.chase.take().map(|chase| chase.name)
   })
}

fn stop() {
   if let Some(name) = end() {
      screen::toast(&format!("You no longer follow {name}"));
   }
}

async fn follow(user: u64) {
   let name = access::user_name(user)
      .await
      .unwrap_or_else(|| "this person".to_owned());
   let Some(me) = app::me() else {
      screen::toast("Discord isn't ready yet. Try again in a moment");
      return;
   };
   let mut chase = Chase::new(user, name.clone(), 0);
   let shown = match screen::add_panel(Some(&panel(&chase))) {
      Ok(shown) => shown,
      Err(err) => {
         app::warn(&format!("no panel for following: {}", err.name()));
         screen::toast("Follow User doesn't work in this Discord version");
         return;
      },
   };
   let look = STATE.with_borrow_mut(|state| {
      state.rounds += 1;
      chase.round = state.rounds;
      chase.meet(me, &state.voices);
      let waits = chase.next(me, &state.voices) == Next::Nothing;
      state.panel = Some(shown);
      state.chase = Some(chase);
      (!waits).then_some(state.rounds)
   });
   match look {
      Some(round) => app::later(Hook::Now, round),
      None => screen::toast(&format!("Following {name}. You join voice when they do")),
   }
}

fn plan(round: u64, me: u64) -> Option<(String, Step)> {
   let at = app::clock();
   STATE.with_borrow_mut(|state| {
      let chase = state.chase.as_mut().filter(|chase| chase.round == round)?;
      let step = match chase.next(me, &state.voices) {
         Next::Nothing => Step::Nothing,
         Next::Busy(spot) => Step::Busy(spot, state.voices.others_in(spot.channel, me)),
         Next::Go(spot) => {
            match chase.pace(at) {
               Pace::Ready => Step::Go(spot, state.voices.others_in(spot.channel, me)),
               Pace::Wait(ms) => Step::Wait(u32::try_from(ms).unwrap_or(SETTLE_MS)),
               Pace::TooMany => Step::TooMany,
            }
         },
      };
      Some((chase.name.clone(), step))
   })
}

async fn look(round: u64) {
   let Some(me) = app::me() else {
      return;
   };
   while let Some((name, step)) = plan(round, me) {
      match step {
         Step::Nothing => return,
         Step::Wait(ms) => app::sleep(ms).await,
         Step::TooMany => {
            end();
            screen::toast(&format!(
               "{name} keeps switching channels, so you no longer follow them"
            ));
            return;
         },
         Step::Busy(spot, inside) => {
            let place = place_name(access::room(spot, me, inside).await.name);
            screen::toast(&format!(
               "{name} is in {place}. You're in another call, so you stay in it"
            ));
            return;
         },
         Step::Go(spot, inside) => {
            enter(round, me, &name, spot, inside).await;
            return;
         },
      }
   }
}

fn place_name(name: Option<String>) -> String {
   name.unwrap_or_else(|| "a voice channel".to_owned())
}

fn set_off(round: u64, me: u64, spot: Spot) -> bool {
   let at = app::clock();
   STATE.with_borrow_mut(|state| {
      let Some(chase) = state.chase.as_mut().filter(|chase| chase.round == round) else {
         return false;
      };
      if chase.next(me, &state.voices) != Next::Go(spot) {
         return false;
      }
      chase.joining(spot.channel, at);
      true
   })
}

fn never_arrived(channel: u64) -> bool {
   STATE.with_borrow_mut(|state| {
      state
         .chase
         .as_mut()
         .is_some_and(|chase| chase.never_arrived(channel))
   })
}

async fn enter(round: u64, me: u64, name: &str, spot: Spot, inside: usize) {
   let room = access::room(spot, me, inside).await;
   let place = place_name(room.name);
   match room.door {
      Door::Open => {},
      Door::NotVoice => {
         screen::toast(&format!(
            "{name} is in a stage channel. You only follow into voice channels"
         ));
         return;
      },
      Door::Locked => {
         screen::toast(&format!("{name} is in {place}, but you can't join it"));
         return;
      },
      Door::Full => {
         screen::toast(&format!("{place} is full, so you can't follow {name}"));
         return;
      },
   }
   if !set_off(round, me, spot) {
      return;
   }
   match calls::join(spot.channel).await {
      Ok(()) => screen::toast(&format!("Following {name} into {place}")),
      Err(err) => {
         app::warn(&format!("joining {}: {}", spot.channel, err.name()));
         if err == Trouble::OtherSystem {
            end();
            screen::toast("Follow User doesn't work in this Discord version");
         } else if never_arrived(spot.channel) {
            screen::toast(&format!("Couldn't follow {name} into {place}"));
         }
         return;
      },
   }
   app::sleep(ARRIVE_MS).await;
   if never_arrived(spot.channel) {
      screen::toast(&format!("Couldn't follow {name} into {place}"));
   }
}

fn menu_row(label: &str, icon: &str) -> Row {
   Row {
      face:       Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Named(icon.to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: true,
      children:   Vec::new(),
   }
}

struct FollowUser;

#[velacord_sdk::plugin(
   platform: "windows",
   tags: Hook,
   description: "Right-click someone to follow them: when they enter a voice channel you can join, you join it too",
   warning: "While you follow someone, it joins voice channels for you, with your microphone on if you aren't muted. It only takes you out of a call if you were in it with that person or alone. It ends when you press Stop following, switch accounts or close Discord. Saves nothing",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FollowUser {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = vec![
         events::listen(Hook::Voice, Event::VoiceStateUpdate, all).map_err(|_| {
            "This Discord version doesn't share voice updates with plugins".to_owned()
         })?,
      ];
      for (hook, event) in [
         (Hook::Batch, Event::VoiceStateUpdateBatch.name()),
         (Hook::Passive, Event::PassiveUpdateV2.name()),
         (Hook::Ready, Event::Ready.name()),
         (Hook::Seed, Event::ReadySupplemental.name()),
         (Hook::Seed, Event::GuildCreate.name()),
         (Hook::GuildGone, Event::GuildDelete.name()),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => app::note(&format!("{event} is not followed: {}", err.name())),
         }
      }
      let mut menus = Vec::new();
      for (hook, row) in [
         (Hook::Follow, menu_row("Follow into voice", "UserPlay")),
         (Hook::Stop, menu_row("Stop following", "UserMinus")),
      ] {
         let action = menus::add(hook, On::Person, &row)
            .map_err(|err| format!("no menu entry: {}", err.name()))?;
         menus.push(action);
      }
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.menus = menus;
      });
      Ok(())
   }

   async fn account(_user: u64) {
      STATE.with_borrow_mut(|state| state.voices.clear());
      stop();
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Voice | Hook::Batch => {
            for placed in placed_in(&json) {
               learn(&placed);
            }
         },
         Hook::Passive => {
            let guild = id(&json, "guild_id");
            let mut found = Vec::new();
            if let Some(updated) = json.at("updated_voice_states") {
               collect(&updated, guild, &mut found);
            }
            if let Some(gone) = json.at("removed_voice_states") {
               found.extend(gone.items().iter().filter_map(|user| {
                  Some(Placed {
                     user: user.as_id()?,
                     guild,
                     channel: None,
                  })
               }));
            }
            for placed in &found {
               learn(placed);
            }
         },
         Hook::Ready => {
            STATE.with_borrow_mut(|state| state.voices.clear());
            seed(&json);
         },
         Hook::Seed => seed(&json),
         Hook::GuildGone => {
            let gone = json.truth("unavailable") != Some(true);
            if let Some(guild) = id(&json, "id").filter(|_| gone) {
               STATE.with_borrow_mut(|state| state.voices.forget_guild(guild));
            }
         },
         Hook::Follow | Hook::Stop | Hook::Settle | Hook::Now => {},
      }
   }

   async fn later(tag: Hook, round: u64) {
      if tag == Hook::Settle {
         app::sleep(SETTLE_MS).await;
      }
      look(round).await;
   }

   fn row_fits(tag: Hook, target: On, user: u64) -> bool {
      if target != On::Person || app::me() == Some(user) {
         return false;
      }
      let followed =
         STATE.with_borrow(|state| state.chase.as_ref().is_some_and(|chase| chase.who == user));
      match tag {
         Hook::Follow => !followed,
         Hook::Stop => followed,
         _ => false,
      }
   }

   async fn row_chosen(tag: Hook, _child: Option<u32>, _target: On, user: u64) {
      match tag {
         Hook::Follow => follow(user).await,
         Hook::Stop => stop(),
         _ => {},
      }
   }

   async fn touched(tag: Hook, event: view::Touch, _place: velacord_sdk::Spot) {
      if tag == Hook::Stop && matches!(event, view::Touch::Pressed) {
         stop();
      }
   }
}
