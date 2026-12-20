use phoenix_runtime::Tweak;
use plugin_harness::{
   Draft,
   scenario,
};

scenario!(starts_replies_quiet_or_strips_the_ping, |app| {
   let quiet = app.tweaks().contains(&Tweak::ReplyPingOff);
   let sent = app
      .post(Draft::new("on it").replying_to(900))
      .expect("the reply is sent");

   assert_eq!(sent.pings_reply(), quiet);
   assert_eq!(sent.content(), "on it");
});

scenario!(hands_the_choices_to_the_reply_bar, |app| {
   if !app.tweaks().contains(&Tweak::ReplyPingOff) {
      return;
   }
   assert_eq!(app.tweaks(), [Tweak::ReplyPingOff, Tweak::ReplyPingShift]);

   app.setting("people").text("11, 22");
   app.setting("roles").text("33");
   assert_eq!(app.tweaks(), [
      Tweak::ReplyPingFor(11),
      Tweak::ReplyPingFor(22),
      Tweak::ReplyPingOff,
      Tweak::ReplyPingRole(33),
      Tweak::ReplyPingShift,
   ]);

   app.setting("who").text("others");
   app.setting("shift_pings").switch(false);
   app.setting("people").text("");
   app.setting("roles").text("");
   assert_eq!(app.tweaks(), [Tweak::ReplyPingExcept, Tweak::ReplyPingOff]);
});
