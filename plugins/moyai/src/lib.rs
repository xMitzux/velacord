use std::cell::{
   Cell as Flag,
   RefCell,
};

use velacord::plugin::{
   audio::{
      AudioError,
      Sound,
      play,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      now,
   },
   log::{
      Level,
      write,
   },
   ui::{
      current_place,
      toast,
   },
};
use velacord_sdk::{
   Event,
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

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(key = "messages", title = "Boom on messages", default = true)]
   messages:  bool,
   #[setting(key = "reactions", title = "Boom on reactions", default = true)]
   reactions: bool,
   #[setting(key = "own", title = "Boom on your own moyai too", default = false)]
   own:       bool,
   #[setting(
      key = "volume",
      title = "Volume",
      description = "From 0 to 100",
      default = 60.0
   )]
   volume:    f64,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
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
   channel.is_some() && current_place().channel == channel
}

async fn boom(options: &Options) {
   let at = now();
   if at.saturating_sub(LAST.get()) < COOLDOWN_MS {
      return;
   }
   LAST.set(at);
   match play(Sound::Bytes(boom_sound()), volume(options)).await {
      Ok(()) | Err(AudioError::Busy) => {},
      Err(err) => {
         write(Level::Warn, &format!("moyai: play: {}", err.name()));
         if !WARNED.replace(true) {
            toast("Moyai can't play sounds on this computer");
         }
      },
   }
}

struct Moyai;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway, audio],
   settings: Options,
   description: "Plays a deep boom when someone sends or reacts with the moyai emoji in the channel you have open",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for Moyai {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![subscribe(Hook::Message.into(), Event::MessageCreate.name(), all)?];
      match subscribe(Hook::Reaction.into(), REACTION_ADD, all) {
         Ok(hook) => hooks.push(hook),
         Err(err) => write(Level::Info, &format!("moyai: reactions not followed: {}", err.name())),
      }
      HOOKS.set(hooks);
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let options = options();
      let me = current_user();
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
            let json = payload.json();
            let user = json.get("user_id").and_then(|id| id.unsigned());
            if !options.own && me.is_some() && user == me {
               return;
            }
            let name = json
               .get("emoji")
               .and_then(|emoji| emoji.get("name"))
               .and_then(|name| name.text());
            if name.as_deref() == Some(MOYAI) {
               boom(&options).await;
            }
         },
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
   }
}
