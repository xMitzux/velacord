use phoenix_runtime::Decoration;
use plugin_harness::{
   App,
   Message,
   with_plugin,
};

const SENT: u64 = 100_000_000_000 << 22;

fn beside_the_name(app: &App, took_ms: u64) -> Vec<String> {
   let id = SENT + (took_ms << 22);
   app.happens(&Message::new(id).nonce(SENT));
   app.drawn(Decoration::HeaderOfMessage, id)
}

#[test]
fn marks_a_message_that_took_seven_seconds() {
   with_plugin(|app| {
      let header = beside_the_name(app, 7_000);
      assert_eq!((header.len(), &*header[1]), (2, "7.0s"));
   });
}

#[test]
fn leaves_a_fast_message_alone() {
   with_plugin(|app| assert!(beside_the_name(app, 100).is_empty()));
}
