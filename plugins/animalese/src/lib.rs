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
   host::current_user,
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

const LETTERS_MAX: usize = 48;
const LETTER_MS: u32 = 55;
const GAP_MS: u32 = 35;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Message,
}

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(key = "own", title = "Babble your own messages too", default = false)]
   own:    bool,
   #[setting(
      key = "pitch",
      title = "Voice pitch",
      description = "From -10 (deep) to 10 (squeaky)",
      default = 0.0
   )]
   pitch:  f64,
   #[setting(
      key = "volume",
      title = "Volume",
      description = "From 0 to 100",
      default = 40.0
   )]
   volume: f64,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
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
      40
   }
}

#[expect(clippy::cast_precision_loss, reason = "small numbers only")]
fn base_pitch(author: u64, options: &Options) -> f32 {
   let shift = if options.pitch.is_finite() {
      options.pitch.clamp(-10.0, 10.0)
   } else {
      0.0
   };
   let voice = (author % 7) as f32 * 18.0;
   #[expect(clippy::cast_possible_truncation, reason = "clamped to -10..=10")]
   let shift = shift as f32 * 22.0;
   (260.0 + voice + shift).max(90.0)
}

#[expect(clippy::cast_precision_loss, reason = "letter offsets are tiny")]
fn babble(text: &str, base: f32) -> Option<Vec<u8>> {
   let mut notes = Vec::new();
   let mut letters = 0;
   for c in text.chars() {
      if letters >= LETTERS_MAX {
         break;
      }
      if c.is_whitespace() {
         notes.push(Note::rest(GAP_MS));
         continue;
      }
      if !c.is_alphanumeric() {
         continue;
      }
      letters += 1;
      let step = (u32::from(c.to_ascii_lowercase()) % 12) as f32;
      let hz = base * 2_f32.powf(step / 24.0);
      notes.push(Note::new(hz, LETTER_MS).wave(Wave::Triangle).slide(-120.0));
   }
   (letters > 0).then(|| melody(&notes, 0.8))
}

struct Animalese;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway, audio],
   settings: Options,
   description: "Babbles new messages in the channel you have open in a cute animal voice",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for Animalese {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      HOOKS.set(vec![subscribe(Hook::Message.into(), Event::MessageCreate.name(), all)?]);
      Ok(())
   }

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      let channel = payload.channel();
      if channel.is_none() || current_place().channel != channel {
         return;
      }
      let options = options();
      let author = payload.author().unwrap_or_default();
      if !options.own && current_user() == Some(author) {
         return;
      }
      let Some(sound) = payload
         .content()
         .and_then(|text| babble(&text, base_pitch(author, &options)))
      else {
         return;
      };
      match play(Sound::Bytes(sound), volume(&options)).await {
         Ok(()) | Err(AudioError::Busy) => {},
         Err(err) => {
            write(Level::Warn, &format!("animalese: play: {}", err.name()));
            if !WARNED.replace(true) {
               toast("Animalese can't play sounds on this computer");
            }
         },
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
   }
}
