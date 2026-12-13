use phoenix_runtime::Decoration;
use plugin_harness::{
   App,
   Event,
   Message,
   scenario,
};

fn under(app: &App, message: u64) -> String {
   app.decorations(Decoration::MessageContent, message)
      .iter()
      .map(|drawn| drawn.text())
      .collect::<Vec<_>>()
      .join("\n")
}

scenario!(warns_about_a_program_disguised_as_a_picture, |app| {
   app.gateway(Event::MessageCreate, &Message::new(900).file("holiday.png.exe"));

   let banners = app.banners();
   assert!(
      banners
         .iter()
         .any(|banner| banner.title == "⛔ someone sent you a dangerous file"),
      "{:?}",
      banners.iter().map(|banner| &banner.title).collect::<Vec<_>>()
   );
   assert!(under(app, 900).contains("holiday.png.exe"));
});

scenario!(leaves_a_plain_message_alone, |app| {
   app.gateway(Event::MessageCreate, &Message::new(900).saying("see you at 8 tomorrow"));

   assert!(app.banners().is_empty());
   assert_eq!(under(app, 900), "");
});

scenario!(holds_back_a_message_with_the_login_token, |app| {
   assert_eq!(app.send("mfa.abcdefghijklmnopqrstuvwxyz0123456789 1"), None);
   assert_eq!(app.toasts(), [
      "Message not sent: it contains your login token. Never share it with anyone."
   ]);
   assert_eq!(app.send("hello there").as_deref(), Some("hello there"));
});
