use std::cell::RefCell;

use exports::velacord::plugin::gateway_send_handler::Verdict;
use velacord::plugin::{
   gateway_send::{
      SendHook,
      intercept,
   },
   json::Value,
   ui::toast,
};
use velacord_sdk::SendOp;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "tellWhenKept",
      title = "Tell me when I stayed online",
      description = "Show a short message each time Discord tried to set you idle",
      default = false
   )]
   tell_when_kept: bool,
}

thread_local! {
   static HOOK: RefCell<Option<SendHook>> = const { RefCell::new(None) };
   static CHOSEN: RefCell<String> = RefCell::new("online".to_owned());
}

fn status_of(presence: &Value) -> Option<String> {
   presence.get("status").and_then(|status| status.text())
}

fn stepped_away(presence: &Value) -> bool {
   let afk = presence
      .get("afk")
      .and_then(|afk| afk.boolean())
      .unwrap_or(false);
   let since = presence
      .get("since")
      .and_then(|since| since.unsigned())
      .unwrap_or(0);
   afk || since > 0
}

struct CustomIdle;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [gateway_send],
   description: "Keeps your chosen status when you step away, instead of letting Discord set you idle",
   warning: "Others do not see that you are away. Discord also treats you as active, so it may not send push messages to your phone while you are away",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for CustomIdle {
   async fn init() -> Result<(), String> {
      let hook = intercept(0, SendOp::PresenceUpdate.op())?;
      HOOK.set(Some(hook));
      Ok(())
   }

   fn gateway_send(_tag: u32, op: u32, d: String) -> Verdict {
      if op != SendOp::PresenceUpdate.op() {
         return Verdict::Keep;
      }
      let Some(presence) = Value::parse(&d) else {
         return Verdict::Keep;
      };
      let Some(status) = status_of(&presence) else {
         return Verdict::Keep;
      };
      if !stepped_away(&presence) {
         CHOSEN.set(status);
         return Verdict::Keep;
      }
      if status != "idle" {
         return Verdict::Keep;
      }
      let chosen = CHOSEN.with_borrow(Clone::clone);
      if chosen == "idle" {
         return Verdict::Keep;
      }
      let changed = presence.set("status", &format!("\"{chosen}\""))
         && presence.set("since", "0")
         && presence.set("afk", "false");
      if !changed {
         return Verdict::Keep;
      }
      if Options::load().tell_when_kept {
         toast("You stepped away, so Discord tried to set you idle. Your status stays as you chose it.");
      }
      Verdict::Replace(presence.to_text())
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      if options.tell_when_kept {
         toast("You will see a message when you are kept online");
      } else {
         toast("No more messages when you are kept online");
      }
   }
}
