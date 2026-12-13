use std::cell::{
   Cell as Flag,
   RefCell,
};

use velacord::plugin::{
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
   navigation::{
      NavigationError,
      open_channel,
   },
   ui::{
      current_place,
      toast,
   },
};
use velacord_sdk::Event;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Message,
}

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(key = "dms", title = "Open new direct messages", default = true)]
   dms:      bool,
   #[setting(
      key = "mentions",
      title = "Open server messages that mention you",
      default = false
   )]
   mentions: bool,
   #[setting(
      key = "wait",
      title = "Wait between jumps (seconds)",
      description = "Stops a busy chat from pulling you back and forth, from 2 to 120",
      default = 10.0
   )]
   wait:     f64,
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

fn mentions_me(payload: &Payload, me: u64) -> bool {
   let content = payload.content().unwrap_or_default();
   if content.contains(&format!("<@{me}>")) || content.contains(&format!("<@!{me}>")) {
      return true;
   }
   payload.json().get("mentions").is_some_and(|list| {
      list
         .items()
         .iter()
         .any(|user| user.get("id").and_then(|id| id.unsigned()) == Some(me))
   })
}

struct AutoJump;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway, navigation],
   settings: Options,
   description: "Opens the chat of a new direct message or mention for you as soon as it arrives",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for AutoJump {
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
      let Some(me) = current_user() else {
         return;
      };
      let Some(channel) = payload.channel() else {
         return;
      };
      if payload.author() == Some(me) || current_place().channel == Some(channel) {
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
      let at = now();
      if at.saturating_sub(LAST.get()) < wait_ms(&options) {
         return;
      }
      LAST.set(at);
      match open_channel(guild, channel) {
         Ok(()) | Err(NavigationError::TooFast) => {},
         Err(err) => {
            write(Level::Warn, &format!("auto-jump: open: {}", err.name()));
            if !WARNED.replace(true) {
               toast("Auto Jump couldn't open the chat");
            }
         },
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
   }
}
