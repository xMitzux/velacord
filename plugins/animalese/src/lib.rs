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

const LETTERS_MAX: usize = 48;
const LETTER_MS: u32 = 55;
const GAP_MS: u32 = 35;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Message,
}

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(key = "own", title = "Babble your own messages too", usual = false)]
   own:    bool,
   #[option(
      key = "pitch",
      title = "Voice pitch",
      about = "From -10 (deep) to 10 (squeaky)",
      usual = 0.0
   )]
   pitch:  f64,
   #[option(
      key = "volume",
      title = "Volume",
      about = "From 0 to 100",
      usual = 40.0
   )]
   volume: f64,
}

thread_local! {
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
   static HOOKS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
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
   options: Options,
   description: "Babbles new messages in the channel you have open in a cute animal voice",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for Animalese {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      HOOKS.set(vec![events::listen(
         Hook::Message,
         Event::MessageCreate,
         all,
      )?]);
      Ok(())
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      let channel = payload.channel();
      if channel.is_none() || screen::here().channel != channel {
         return;
      }
      let options = options();
      let author = payload.author().unwrap_or_default();
      if !options.own && app::me() == Some(author) {
         return;
      }
      let Some(sound) = payload
         .content()
         .and_then(|text| babble(&text, base_pitch(author, &options)))
      else {
         return;
      };
      match sound::play(Clip::Bytes(sound), volume(&options)).await {
         Ok(()) | Err(Trouble::Busy) => {},
         Err(err) => {
            app::warn(&format!("animalese: play: {}", err.name()));
            if !WARNED.replace(true) {
               screen::toast("Animalese can't play sounds on this computer");
            }
         },
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
   }
}
