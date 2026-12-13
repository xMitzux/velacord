use std::cell::RefCell;

use exports::velacord::plugin::gateway_send_handler::Verdict;
use velacord::plugin::{
   gateway_send::{
      SendHook,
      intercept,
      resend_presence,
   },
   json::Value,
   ui::toast,
};
use velacord_sdk::SendOp;

const PLAYING: u64 = 0;
const STREAMING: u64 = 1;
const LISTENING: u64 = 2;
const WATCHING: u64 = 3;
const CUSTOM_STATUS: u64 = 4;
const COMPETING: u64 = 5;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "hidePlaying",
      title = "Hide games",
      description = "Others will not see what you are playing",
      default = true
   )]
   hide_playing:   bool,
   #[setting(
      key = "hideStreaming",
      title = "Hide streaming",
      description = "Others will not see that you are streaming",
      default = false
   )]
   hide_streaming: bool,
   #[setting(
      key = "hideListening",
      title = "Hide listening",
      description = "Others will not see what you listen to, like Spotify",
      default = false
   )]
   hide_listening: bool,
   #[setting(
      key = "hideWatching",
      title = "Hide watching",
      description = "Others will not see what you are watching",
      default = false
   )]
   hide_watching:  bool,
   #[setting(
      key = "hideCompeting",
      title = "Hide competing",
      description = "Others will not see what you are competing in",
      default = false
   )]
   hide_competing: bool,
   #[setting(
      key = "alwaysHide",
      title = "Always hide these",
      description = "Activity names to hide no matter what, separated by commas",
      default = ""
   )]
   always_hide:    String,
   #[setting(
      key = "alwaysShow",
      title = "Always show these",
      description = "Activity names that stay visible even when their kind is hidden, separated by commas",
      default = ""
   )]
   always_show:    String,
}

thread_local! {
   static HOOK: RefCell<Option<SendHook>> = const { RefCell::new(None) };
}

fn names(list: &str) -> Vec<String> {
   list
      .split(',')
      .map(|name| name.trim().to_lowercase())
      .filter(|name| !name.is_empty())
      .collect()
}

fn kind_hidden(options: &Options, kind: u64) -> bool {
   match kind {
      PLAYING => options.hide_playing,
      STREAMING => options.hide_streaming,
      LISTENING => options.hide_listening,
      WATCHING => options.hide_watching,
      COMPETING => options.hide_competing,
      _ => false,
   }
}

fn keep(activity: &Value, options: &Options, hide: &[String], show: &[String]) -> bool {
   let kind = activity
      .get("type")
      .and_then(|kind| kind.unsigned())
      .unwrap_or(PLAYING);
   if kind == CUSTOM_STATUS {
      return true;
   }
   let name = activity
      .get("name")
      .and_then(|name| name.text())
      .unwrap_or_default()
      .to_lowercase();
   if hide.contains(&name) {
      return false;
   }
   if show.contains(&name) {
      return true;
   }
   !kind_hidden(options, kind)
}

struct IgnoreActivities;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [gateway_send],
   description: "Hides the games and other activities you choose, like music or apps, from your status, only for others",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for IgnoreActivities {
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
      let Some(activities) = presence.get("activities") else {
         return Verdict::Keep;
      };
      let all = activities.items();
      if all.is_empty() {
         return Verdict::Keep;
      }
      let options = Options::load();
      let hide = names(&options.always_hide);
      let show = names(&options.always_show);
      let kept = all
         .iter()
         .filter(|activity| keep(activity, &options, &hide, &show))
         .map(Value::to_text)
         .collect::<Vec<_>>();
      if kept.len() == all.len() {
         return Verdict::Keep;
      }
      if !presence.set("activities", &format!("[{}]", kept.join(","))) {
         return Verdict::Keep;
      }
      Verdict::Replace(presence.to_text())
   }

   async fn setting_changed(_key: OptionsKey, _options: Options) {
      if resend_presence().is_ok() {
         toast("Saved. Your status is updated now.");
      } else {
         toast("Saved. Your status updates the next time an activity changes.");
      }
   }
}
