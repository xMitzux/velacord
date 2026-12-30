use std::time::Duration;

use plugin_harness::{
   App,
   Message,
   with_plugin,
};
use serde_json::{
   Value,
   json,
};

const HERE: u64 = 500;

fn sent(app: &App, id: u64, server: Option<u64>) {
   let mine = Message::new(id)
      .channel(HERE)
      .author(app.me())
      .text("hello");
   let mut local = mine.json().clone();
   local["guild_id"] = Value::Null;
   app.happens(("MESSAGE_CREATE", local));
   app.happens(&match server {
      Some(server) => mine.server(server),
      None => mine,
   });
}

fn deleted(app: &App, id: u64) {
   let here = HERE.to_string();
   let gone = json!({ "id": id.to_string(), "channel_id": here, "guild_id": null });
   app.happens(("MESSAGE_DELETE", gone));
}

fn stored(app: &App) -> String {
   phoenix_runtime::press("message-vault", "count");
   app.wait(Duration::from_millis(50));
   app.toasts().pop().expect("the vault says how many it has")
}

#[test]
fn keeps_direct_messages_but_no_server_nobody_picked() {
   with_plugin(|app| {
      sent(app, 900, Some(7));
      deleted(app, 900);
      assert_eq!(stored(app), "It kept 0 deleted messages");
      sent(app, 901, None);
      deleted(app, 901);
      assert_eq!(stored(app), "It kept 1 deleted message");
   });
}
