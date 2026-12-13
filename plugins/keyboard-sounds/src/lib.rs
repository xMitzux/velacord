use std::cell::{
   Cell as Counter,
   RefCell,
};

use exports::velacord::plugin::composer_handler::KeyVerdict;
use velacord::plugin::{
   audio::{
      AudioError,
      Sound,
      play,
   },
   composer::{
      KeyHook,
      Keystroke,
      hook_keys,
   },
   host::defer,
   log::{
      Level,
      write,
   },
   types::Place,
   ui::toast,
};
use velacord_sdk::tone::{
   SAMPLE_RATE,
   wav,
};

const LETTER: u64 = 0;
const SPACE: u64 = 1;
const ENTER: u64 = 2;
const DELETE: u64 = 3;
const VARIANTS: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Style {
   #[choice(value = "clicky", label = "Clicky")]
   Clicky,
   #[choice(value = "thocky", label = "Deep and soft")]
   Thocky,
   #[choice(value = "typewriter", label = "Typewriter")]
   Typewriter,
   #[choice(value = "bubbles", label = "Bubbles")]
   Bubbles,
}

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(key = "style", title = "Sound", default = Style::Clicky)]
   style:  Style,
   #[setting(key = "volume", title = "Volume", description = "From 0 to 100", default = 40.0)]
   volume: f64,
}

struct Sounds {
   letters: Vec<Vec<u8>>,
   space:   Vec<u8>,
   enter:   Vec<u8>,
   delete:  Vec<u8>,
   volume:  u8,
}

thread_local! {
   static SOUNDS: RefCell<Option<Sounds>> = const { RefCell::new(None) };
   static HOOK: RefCell<Option<KeyHook>> = const { RefCell::new(None) };
   static TURN: Counter<usize> = const { Counter::new(0) };
   static WARNED: Counter<bool> = const { Counter::new(false) };
}

struct Noise(u32);

impl Noise {
   fn next(&mut self) -> f32 {
      self.0 ^= self.0 << 13;
      self.0 ^= self.0 >> 17;
      self.0 ^= self.0 << 5;
      (self.0 as f32 / u32::MAX as f32) * 2.0 - 1.0
   }
}

struct Strike {
   ms:     u32,
   tone:   f32,
   body:   f32,
   noise:  f32,
   decay:  f32,
   bend:   f32,
}

fn strike(shape: &Strike, seed: u32) -> Vec<u8> {
   let rate = SAMPLE_RATE as f32;
   let count = (u64::from(shape.ms) * u64::from(SAMPLE_RATE) / 1000) as usize;
   let mut noise = Noise(seed.max(1));
   let mut phase = 0.0_f32;
   let mut samples = Vec::with_capacity(count);
   for index in 0..count {
      let at = index as f32 / rate;
      let envelope = (-at * shape.decay).exp();
      let hz = (shape.tone + shape.bend * at).max(30.0);
      phase += hz / rate;
      let wave = (phase * std::f32::consts::TAU).sin() * shape.body;
      let hiss = noise.next() * shape.noise * (-at * shape.decay * 2.5).exp();
      let value = (wave + hiss) * envelope * 0.7;
      samples.push((value.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16);
   }
   wav(&samples)
}

fn shape_for(style: Style, kind: u64, variant: usize) -> Strike {
   let wobble = 1.0 + (variant as f32 - 1.5) * 0.04;
   let (tone, body, noise, decay, ms, bend) = match (style, kind) {
      (Style::Clicky, ENTER) => (1500.0, 0.25, 0.9, 70.0, 60, 0.0),
      (Style::Clicky, SPACE) => (900.0, 0.3, 0.7, 60.0, 55, 0.0),
      (Style::Clicky, _) => (2200.0, 0.2, 0.8, 110.0, 35, 0.0),
      (Style::Thocky, ENTER) => (140.0, 0.9, 0.25, 30.0, 90, -200.0),
      (Style::Thocky, SPACE) => (120.0, 0.9, 0.2, 28.0, 90, -150.0),
      (Style::Thocky, _) => (190.0, 0.85, 0.25, 45.0, 60, -300.0),
      (Style::Typewriter, ENTER) => (2093.0, 0.8, 0.05, 6.0, 450, 0.0),
      (Style::Typewriter, SPACE) => (320.0, 0.4, 0.7, 40.0, 70, 0.0),
      (Style::Typewriter, _) => (700.0, 0.35, 0.9, 80.0, 45, 0.0),
      (Style::Bubbles, ENTER) => (500.0, 0.9, 0.0, 14.0, 160, 2400.0),
      (Style::Bubbles, SPACE) => (300.0, 0.9, 0.0, 20.0, 110, 1500.0),
      (Style::Bubbles, _) => (650.0, 0.9, 0.0, 30.0, 70, 3000.0),
   };
   Strike {
      ms,
      tone: tone * wobble,
      body,
      noise,
      decay,
      bend,
   }
}

fn build(options: &Options) -> Sounds {
   let make = |kind: u64, variant: usize| strike(&shape_for(options.style, kind, variant), 0x9E37 + variant as u32 * 7919 + kind as u32 * 104_729);
   let volume = if options.volume.is_finite() { options.volume.clamp(0.0, 100.0).round() as u8 } else { 40 };
   Sounds {
      letters: (0..VARIANTS).map(|variant| make(LETTER, variant)).collect(),
      space: make(SPACE, 1),
      enter: make(ENTER, 1),
      delete: make(DELETE, 2),
      volume,
   }
}

fn kind_of(key: &Keystroke) -> Option<u64> {
   if key.ctrl || key.alt {
      return None;
   }
   match key.key.to_lowercase().as_str() {
      "enter" | "return" => Some(ENTER),
      "space" | " " => Some(SPACE),
      "backspace" | "delete" => Some(DELETE),
      _ if key.text.as_deref().is_some_and(|text| !text.is_empty()) => {
         if key.text.as_deref() == Some(" ") { Some(SPACE) } else { Some(LETTER) }
      },
      _ => None,
   }
}

fn sound_for(kind: u64) -> Option<(Vec<u8>, u8)> {
   SOUNDS.with_borrow_mut(|sounds| {
      let sounds = sounds.get_or_insert_with(|| build(&Options::load()));
      if sounds.volume == 0 {
         return None;
      }
      let bytes = match kind {
         SPACE => sounds.space.clone(),
         ENTER => sounds.enter.clone(),
         DELETE => sounds.delete.clone(),
         _ => {
            let turn = (TURN.get() + 1) % VARIANTS;
            TURN.set(turn);
            sounds.letters[turn].clone()
         },
      };
      Some((bytes, sounds.volume))
   })
}

struct KeyboardSounds;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [messages, audio],
   settings: Options,
   description: "Plays a soft click for every key you type in the message box, with clicky, deep, typewriter or bubble sounds",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for KeyboardSounds {
   async fn init() -> Result<(), String> {
      let hook = hook_keys(0).map_err(|err| format!("no key hook in this build: {}", err.name()))?;
      HOOK.set(Some(hook));
      Ok(())
   }

   fn composer_key(_tag: u32, key: Keystroke, _place: Place) -> KeyVerdict {
      if let Some(kind) = kind_of(&key) {
         defer(0, kind);
      }
      KeyVerdict::Keep
   }

   async fn deferred(_tag: u32, kind: u64) {
      let Some((bytes, volume)) = sound_for(kind) else {
         return;
      };
      match play(Sound::Bytes(bytes), volume).await {
         Ok(()) | Err(AudioError::Busy) => {},
         Err(err) => {
            write(Level::Warn, &format!("keyboard-sounds: play: {}", err.name()));
            if !WARNED.replace(true) {
               toast("Keyboard sounds can't play on this computer");
            }
         },
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      SOUNDS.set(Some(build(&options)));
   }
}
