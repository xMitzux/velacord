use phoenix_runtime::Tweak::{
   self,
   ReplyPingExcept,
   ReplyPingFor,
   ReplyPingOff,
   ReplyPingRole,
   ReplyPingShift,
};
use plugin_harness::{
   App,
   with_plugin,
};
use serde_json::json;

fn in_the_reply_bar(app: &App) -> bool {
   app.tweaks().contains(&Tweak::ReplyPingOff)
}

#[test]
fn starts_replies_quiet_or_strips_the_ping() {
   with_plugin(|app| {
      let reply = app.post(json!({
         "content": "on it",
         "flags": 0,
         "attachments": [],
         "message_reference": { "message_id": "900" },
         "allowed_mentions": { "replied_user": true },
      }));
      let reply = reply.expect("the reply goes out");
      let pings = reply
         .maybe("/allowed_mentions/replied_user")
         .is_some_and(|pings| pings == true);
      assert_eq!(pings, in_the_reply_bar(app));
      assert_eq!(reply.at("/content"), "on it");
   });
}

#[test]
fn hands_the_choices_to_the_reply_bar() {
   with_plugin(|app| {
      if !in_the_reply_bar(app) {
         return;
      }
      assert_eq!(app.tweaks(), [ReplyPingOff, ReplyPingShift]);

      app.set("people", "11, 22");
      app.set("roles", "33");
      let chosen = [
         ReplyPingFor(11),
         ReplyPingFor(22),
         ReplyPingOff,
         ReplyPingRole(33),
         ReplyPingShift,
      ];
      assert_eq!(app.tweaks(), chosen);

      app.set("who", "others");
      app.set("shift_pings", false);
      app.set("people", "");
      app.set("roles", "");
      assert_eq!(app.tweaks(), [ReplyPingExcept, ReplyPingOff]);
   });
}
