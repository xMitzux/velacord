use phoenix_runtime::Tweak;
use plugin_harness::{
   Api,
   Message,
   scenario,
};

const DELETE: Api = Api::DeleteMessage {
   channel: 500,
   message: 900,
};

scenario!(uses_the_hover_button_or_the_menu, |app| {
   if app.tweaks().contains(&Tweak::QuickDeleteButton) {
      assert_eq!(app.tweaks(), [Tweak::QuickDeleteButton]);
      assert!(!app.has_action());
      return;
   }
   let row = app.action();
   assert_eq!(row.label(), "Quick Delete");
   assert!(row.shown_on(&Message::new(900).by(app.me())));
   assert!(!row.shown_on(&Message::new(901)));
});

scenario!(deletes_without_a_toast, |app| {
   if !app.has_action() {
      return;
   }
   app.reply(DELETE, 204);
   app.action()
      .press(&Message::new(900).in_channel(500).by(app.me()));
   assert_eq!(app.requests(), [DELETE]);
   assert_eq!(app.toasts(), [""; 0]);
});

scenario!(says_when_discord_refuses, |app| {
   if !app.has_action() {
      return;
   }
   app.reply(DELETE, 403);
   app.action()
      .press(&Message::new(900).in_channel(500).by(app.me()));
   assert_eq!(app.toasts(), ["Delete failed: Discord returned HTTP 403"]);
});
