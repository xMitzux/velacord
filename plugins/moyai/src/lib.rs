use velacord_sdk::{
   Hold,
   Trouble,
   app,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   screen,
   sound,
   sound::Clip,
   tone::{
      Note,
      Wave,
      melody,
   },
};

const MOYAI: &str = "\u{1F5FF}";
const REACTION_ADD: &str = "MESSAGE_REACTION_ADD";
const REST_BETWEEN: u64 = 1500;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Message,
   Reaction,
}

velacord_sdk::options! {
   messages = switch(on),
      "Boom on messages";

   reactions = switch(on),
      "Boom on reactions";

   own = switch(off),
      "Boom on your own moyai too";

   volume = number(60.0),
      "Volume",
      "From 0 to 100";
}

velacord_sdk::memory! {
   OPTIONS: Option<Options>;
   LAST: Cell<u64>;
   WARNED: Cell<bool>;
}

fn options() -> Options {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).clone())
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "it stays between 0 and 100"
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
   if at.saturating_sub(LAST.get()) < REST_BETWEEN {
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
      events::listen(Hook::Message, Event::MessageCreate, all).hold()?;
      events::listen(Hook::Reaction, REACTION_ADD, all).offer("reactions not followed");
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
