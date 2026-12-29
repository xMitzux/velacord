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
   travel,
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Message,
}

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(key = "dms", title = "Open new direct messages", usual = true)]
   dms:      bool,
   #[option(
      key = "mentions",
      title = "Open server messages that mention you",
      usual = false
   )]
   mentions: bool,
   #[option(
      key = "wait",
      title = "Wait between jumps (seconds)",
      about = "Stops a busy chat from pulling you back and forth, from 2 to 120",
      usual = 10.0
   )]
   wait:     f64,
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
   reason = "clamped to 2..=120 seconds first"
)]
fn wait_ms(options: &Options) -> u64 {
   let seconds = if options.wait.is_finite() {
      options.wait.clamp(2.0, 120.0)
   } else {
      10.0
   };
   (seconds * 1000.0) as u64
}

fn mentions_me(payload: &Heard, me: u64) -> bool {
   let content = payload.content().unwrap_or_default();
   if content.contains(&format!("<@{me}>")) || content.contains(&format!("<@!{me}>")) {
      return true;
   }
   payload
      .at("mentions")
      .is_some_and(|list| list.items().iter().any(|user| user.id("id") == Some(me)))
}

struct AutoJump;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Opens the chat of a new direct message or mention for you as soon as it arrives",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for AutoJump {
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
      let Some(me) = app::me() else {
         return;
      };
      let Some(channel) = payload.channel() else {
         return;
      };
      if payload.author() == Some(me) || screen::here().channel == Some(channel) {
         return;
      }
      let options = options();
      let guild = payload.guild();
      let wanted = match guild {
         None => options.dms,
         Some(_) => options.mentions && mentions_me(payload, me),
      };
      if !wanted {
         return;
      }
      let at = app::clock();
      if at.saturating_sub(LAST.get()) < wait_ms(&options) {
         return;
      }
      LAST.set(at);
      match travel::to_channel(guild, channel) {
         Ok(()) | Err(Trouble::TooSoon) => {},
         Err(err) => {
            app::warn(&format!("auto-jump: open: {}", err.name()));
            if !WARNED.replace(true) {
               screen::toast("Auto Jump couldn't open the chat");
            }
         },
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
   }
}
