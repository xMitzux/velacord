use phoenix_runtime::Decoration;
use plugin_harness::{
   App,
   Message,
   with_plugin,
};

const MARK: &str = "replied to you";
const MINE: u64 = 800;
const REPLY: u64 = 900;

fn reply(app: &App) -> Message {
   Message::new(REPLY).text("sure").answering(MINE, app.me())
}

fn header(app: &App) -> Vec<String> {
   app.drawn(Decoration::HeaderOfMessage, REPLY)
}

fn is_tinted(app: &App) -> bool {
   !app.drawn(Decoration::MessageText, REPLY).is_empty()
}

#[test]
fn leaves_a_reply_that_pinged_alone() {
   with_plugin(|app| {
      app.set("tint", true);
      app.happens(&reply(app).pinging(app.me()));
      assert!(header(app).is_empty());
      assert!(!is_tinted(app));
   });
}

#[test]
fn marks_a_reply_that_pinged_once_that_is_turned_on() {
   with_plugin(|app| {
      app.set("tint", true);
      app.happens(&reply(app).pinging(app.me()));
      app.set("pinged", true);
      assert_eq!(header(app), [MARK]);
      assert!(is_tinted(app));

      app.set("pinged", false);
      assert!(header(app).is_empty());
      assert!(!is_tinted(app));
   });
}

#[test]
fn marks_a_reply_without_a_ping() {
   with_plugin(|app| {
      app.happens(&reply(app));
      assert_eq!(header(app), [MARK]);
      assert!(!is_tinted(app));

      app.set("tint", true);
      assert!(is_tinted(app));
   });
}

#[test]
fn a_ping_for_someone_else_is_no_ping_for_you() {
   with_plugin(|app| {
      app.happens(&reply(app).pinging(app.me() + 5));
      assert_eq!(header(app), [MARK]);
   });
}

#[test]
fn leaves_replies_to_others_alone() {
   with_plugin(|app| {
      app.set("pinged", true);
      app.happens(&Message::new(REPLY).answering(MINE, app.me() + 5));
      assert!(header(app).is_empty());
   });
}
