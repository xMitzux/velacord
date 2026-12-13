use phoenix_runtime::Decoration;
use plugin_harness::{
   App,
   Event,
   Message,
   scenario,
};

fn tag(app: &App, message: u64) -> Vec<String> {
   app.decorations(Decoration::MessageHeader, message)
      .iter()
      .map(|drawn| drawn.text())
      .collect()
}

scenario!(marks_a_message_with_zero_width_characters, |app| {
   app.gateway(
      Event::MessageCreate,
      &Message::new(900).saying("free\u{200B}nitro\u{200B}here"),
   );
   app.gateway(Event::MessageCreate, &Message::new(901).saying("plain text"));

   assert_eq!(tag(app, 900), ["HIDDEN TEXT"]);
   assert!(tag(app, 901).is_empty());
});

scenario!(marks_a_message_that_flips_text_direction, |app| {
   app.gateway(
      Event::MessageCreate,
      &Message::new(900).saying("invoice_\u{202E}fdp.exe"),
   );

   assert_eq!(tag(app, 900), ["HIDDEN TEXT"]);
});
