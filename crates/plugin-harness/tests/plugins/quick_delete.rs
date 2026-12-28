use phoenix_runtime::{
   MenuTarget,
   Tweak,
};
use plugin_harness::{
   App,
   Message,
   with_plugin,
};

const DELETE: &str = "DELETE /channels/500/messages/900";

fn delete_mine(app: &App, status: u16) -> Vec<String> {
   app.returns(DELETE, status);
   let mine = Message::new(900).channel(500).author(app.me());
   app.row(MenuTarget::Message).press(&mine);
   assert_eq!(app.requests(), [DELETE]);
   app.toasts()
}

#[test]
fn uses_the_hover_button_or_the_menu() {
   with_plugin(|app| {
      if app.tweaks().contains(&Tweak::QuickDeleteButton) {
         assert_eq!(app.tweaks(), [Tweak::QuickDeleteButton]);
         assert!(!app.has_row(MenuTarget::Message));
         return;
      }
      let row = app.row(MenuTarget::Message);
      assert_eq!(row.label(), "Quick Delete");
      assert!(row.shows_on(&Message::new(900).author(app.me())));
      assert!(!row.shows_on(&Message::new(901)));
   });
}

#[test]
fn deletes_without_a_toast() {
   with_plugin(|app| {
      if app.has_row(MenuTarget::Message) {
         assert!(delete_mine(app, 204).is_empty());
      }
   });
}

#[test]
fn says_when_discord_refuses() {
   with_plugin(|app| {
      if app.has_row(MenuTarget::Message) {
         assert_eq!(delete_mine(app, 403), [
            "Delete failed: Discord returned HTTP 403"
         ]);
      }
   });
}
