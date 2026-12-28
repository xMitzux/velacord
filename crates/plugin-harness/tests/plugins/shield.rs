use phoenix_runtime::Decoration;
use plugin_harness::{
   App,
   Message,
   with_plugin,
};

fn under(app: &App, message: u64) -> String {
   app.drawn(Decoration::MessageContent, message).join("\n")
}

#[test]
fn warns_about_a_program_disguised_as_a_picture() {
   with_plugin(|app| {
      app.happens(&Message::new(900).file("holiday.png.exe"));

      let banners = app.banners();
      let warned = |title: &str| banners.iter().any(|banner| banner.title == title);
      assert!(
         warned("⛔ someone sent you a dangerous file"),
         "{banners:?}"
      );
      assert!(under(app, 900).contains("holiday.png.exe"));
   });
}

#[test]
fn leaves_a_plain_message_alone() {
   with_plugin(|app| {
      app.happens(&Message::new(900).text("see you at 8 tomorrow"));

      assert!(app.banners().is_empty());
      assert_eq!(under(app, 900), "");
   });
}

#[test]
fn holds_back_a_message_with_the_login_token() {
   with_plugin(|app| {
      assert_eq!(app.send("mfa.abcdefghijklmnopqrstuvwxyz0123456789 1"), None);
      assert_eq!(app.toasts(), [
         "Message not sent: it contains your login token. Never share it with anyone."
      ]);
      assert_eq!(app.send("hello there").as_deref(), Some("hello there"));
   });
}
