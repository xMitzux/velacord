mod cache;
mod clock;
mod opts;
mod voice;

use std::cell::{
   Cell as Flag,
   RefCell,
};

use velacord_sdk::{
   app,
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   options,
   screen,
   sound::{
      self,
      Clip,
   },
   tone::{
      Note,
      melody,
   },
};

const HOOK_VOICE: u32 = 1;
const HOOK_TICK: u32 = 2;
const TICK_MS: u32 = 20_000;

#[derive(Clone, Copy)]
struct Options {
   every_ms: u64,
   camera:   bool,
   sound:    bool,
}

#[derive(Clone, Copy)]
struct Sharing {
   channel:  u64,
   guild:    Option<u64>,
   screen:   bool,
   camera:   bool,
   since:    u64,
   reminded: u64,
}

#[derive(Default)]
struct State {
   hooks:   Vec<Listener>,
   options: Option<Options>,
   sharing: Option<Sharing>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static TICKING: Flag<bool> = const { Flag::new(false) };
}

fn load_options() -> Options {
   Options {
      every_ms: opts::count("every", 30).max(5) * 60_000,
      camera:   opts::flag("camera", true),
      sound:    opts::flag("sound", false),
   }
}

fn options() -> Options {
   STATE.with_borrow_mut(|state| *state.options.get_or_insert_with(load_options))
}

fn update(mine: Option<voice::Voice>) {
   let options = options();
   let at = app::clock();
   STATE.with_borrow_mut(|state| {
      let next = mine.filter(|voice| voice.stream || (options.camera && voice.video));
      state.sharing = match (state.sharing, next) {
         (Some(before), Some(voice)) if before.channel == voice.channel => {
            Some(Sharing {
               screen: voice.stream,
               camera: voice.video && options.camera,
               ..before
            })
         },
         (_, Some(voice)) => {
            Some(Sharing {
               channel:  voice.channel,
               guild:    voice.guild,
               screen:   voice.stream,
               camera:   voice.video && options.camera,
               since:    at,
               reminded: at,
            })
         },
         (_, None) => None,
      };
   });
}

async fn remind() {
   let options = options();
   let at = app::clock();
   let due = STATE.with_borrow_mut(|state| {
      let sharing = state.sharing.as_mut()?;
      if at.saturating_sub(sharing.reminded) < options.every_ms {
         return None;
      }
      sharing.reminded = at;
      Some(*sharing)
   });
   let Some(sharing) = due else {
      return;
   };
   let what = match (sharing.screen, sharing.camera) {
      (true, true) => "sharing your screen and camera",
      (true, false) => "sharing your screen",
      _ => "showing your camera",
   };
   let place = cache::place_label(sharing.channel, sharing.guild).await;
   let others = voice::count_in(sharing.channel).saturating_sub(1);
   let audience = if others == 0 {
      "Nobody else is in the channel right now.".to_owned()
   } else {
      format!(
         "{} in the channel can see it.",
         cache::plural(others as u64, "person", "people")
      )
   };
   screen::notify(&screen::Note::new(
      &format!("You are still {what}"),
      &format!(
         "For {} in {place}. {audience}",
         clock::span(at.saturating_sub(sharing.since))
      ),
   ));
   if options.sound {
      let tone = melody(
         &[
            Note::new(659.25, 120),
            Note::rest(80),
            Note::new(523.25, 160),
         ],
         0.4,
      );
      if let Err(err) = sound::play(Clip::Bytes(tone), 60).await {
         app::note(&format!("reminder tone: {}", err.name()));
      }
   }
}

struct LiveReminder;

#[velacord_sdk::plugin(
   description: "Reminds you every so often that you are still sharing your screen or camera, with how long and how many people can see it",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for LiveReminder {
   async fn start() -> Result<(), String> {
      options::show(&[
         opts::picker(
            "every",
            "Remind me every",
            "How often to remind you while you are live",
            &[
               ("10", "10 minutes"),
               ("15", "15 minutes"),
               ("30", "30 minutes"),
               ("60", "1 hour"),
            ],
            "30",
         ),
         opts::switch(
            "camera",
            "Also my camera",
            "Remind me while my camera is on, not only my screen",
            true,
         ),
         opts::switch(
            "sound",
            "Play a soft tone",
            "Play a short tone with each reminder",
            false,
         ),
      ]);
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for event in voice::EVENTS {
         match events::listen(HOOK_VOICE, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => app::note(&format!("{event} is not followed: {err:?}")),
         }
      }
      if hooks.is_empty() {
         return Err("This Discord version doesn't share voice updates with plugins".to_owned());
      }
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.options = Some(load_options());
      });
      if !TICKING.replace(true) {
         app::later(HOOK_TICK, 0);
      }
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let Some(me) = app::me() else {
         return;
      };
      let changes = voice::net(voice::handle(&payload.name.clone(), payload));
      if changes.iter().any(|change| change.user == me) {
         update(voice::of(me));
      }
   }

   async fn later(tag: u32, _id: u64) {
      if tag == HOOK_TICK {
         loop {
            app::sleep(TICK_MS).await;
            remind().await;
         }
      }
   }

   async fn changed(_key: String, _value: options::Value) {
      STATE.with_borrow_mut(|state| state.options = Some(load_options()));
      if let Some(me) = app::me() {
         update(voice::of(me));
      }
   }
}
