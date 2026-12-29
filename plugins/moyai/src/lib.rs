use std::cell::{
   Cell as Flag,
   RefCell,
};

use velacord_sdk::{
   Trouble,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   screen,
   sound::{
      self,
      Clip,
   },
   tone::{
      Note,
      Wave,
      melody,
   },
};

const MOYAI: &str = "\u{1F5FF}";
const REACTION_ADD: &str = "MESSAGE_REACTION_ADD";
const COOLDOWN_MS: u64 = 1500;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Message,
   Reaction,
}

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(key = "messages", title = "Boom on messages", usual = true)]
   messages:  bool,
   #[option(key = "reactions", title = "Boom on reactions", usual = true)]
   reactions: bool,
   #[option(key = "own", title = "Boom on your own moyai too", usual = false)]
   own:       bool,
   #[option(
      key = "volume",
      title = "Volume",
      about = "From 0 to 100",
      usual = 60.0
   )]
   volume:    f64,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static HOOKS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
   static LAST: Flag<u64> = const { Flag::new(0) };
   static WARNED: Flag<bool> = const { Flag::new(false) };
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "clamped to 0..=100 first"
)]
fn volume(options: &Options) -> u8 {
   if options.volume.is_finite() {
      options.volume.clamp(0.0, 100.0).round() as u8
   } else {
      60
   }
}

fn boom_sound() -> Vec<u8> {
   melody(
      &[
         Note::new(130.0, 90).wave(Wave::Square).slide(-500.0),
         Note::new(70.0, 520).wave(Wave::Triangle).slide(-45.0),
      ],
      0.9,
   )
}

fn in_open_channel(channel: Option<u64>) -> bool {
   channel.is_some() && screen::here().channel == channel
}

async fn boom(options: &Options) {
   let at = app::clock();
   if at.saturating_sub(LAST.get()) < COOLDOWN_MS {
      return;
   }
   LAST.set(at);
   match sound::play(Clip::Bytes(boom_sound()), volume(options)).await {
      Ok(()) | Err(Trouble::Busy) => {},
      Err(err) => {
         app::warn(&format!("moyai: play: {}", err.name()));
         if !WARNED.replace(true) {
            screen::toast("Moyai can't play sounds on this computer");
         }
      },
   }
}

struct Moyai;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Plays a deep boom when someone sends or reacts with the moyai emoji in the channel you have open",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for Moyai {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = vec![events::listen(Hook::Message, Event::MessageCreate, all)?];
      match events::listen(Hook::Reaction, REACTION_ADD, all) {
         Ok(hook) => hooks.push(hook),
         Err(err) => app::note(&format!("moyai: reactions not followed: {}", err.name())),
      }
      HOOKS.set(hooks);
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let options = options();
      let me = app::me();
      match tag {
         Hook::Message => {
            if !options.messages || !in_open_channel(payload.channel()) {
               return;
            }
            if !options.own && me.is_some() && payload.author() == me {
               return;
            }
            if payload.content().is_some_and(|text| text.contains(MOYAI)) {
               boom(&options).await;
            }
         },
         Hook::Reaction => {
            if !options.reactions || !in_open_channel(payload.channel()) {
               return;
            }
            let json = payload;
            let user = json.id("user_id");
            if !options.own && me.is_some() && user == me {
               return;
            }
            let name = json.text("emoji/name");
            if name.as_deref() == Some(MOYAI) {
               boom(&options).await;
            }
         },
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
   }
}
