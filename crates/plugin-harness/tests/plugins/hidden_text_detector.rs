use phoenix_runtime::Decoration;
use plugin_harness::{
   App,
   Message,
   with_plugin,
};

fn tag(app: &App, id: u64, text: &str) -> Vec<String> {
   app.happens(&Message::new(id).text(text));
   app.drawn(Decoration::HeaderOfMessage, id)
}

#[test]
fn marks_a_message_with_zero_width_characters() {
   with_plugin(|app| {
      assert_eq!(tag(app, 900, "free\u{200B}nitro\u{200B}here"), [
         "HIDDEN TEXT"
      ]);
      assert!(tag(app, 901, "plain text").is_empty());
   });
}

#[test]
fn marks_a_message_that_flips_text_direction() {
   with_plugin(|app| assert_eq!(tag(app, 900, "invoice_\u{202E}fdp.exe"), ["HIDDEN TEXT"]));
}
