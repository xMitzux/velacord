use plugin_harness::{
   App,
   Message,
   with_plugin,
};

use crate::friend_list::{
   playing,
   signs_in,
};

const SILENT: u64 = 1 << 12;

fn stays_quiet(app: &App, id: u64, writer: u64) -> bool {
   let shown = app.send_in(&Message::new(id).author(writer).text("hello"));
   let shown = shown.expect("Discord lets the message in");
   let flags = shown.at("/flags").as_u64();
   flags.is_some_and(|flags| flags & SILENT != 0)
}

#[test]
fn friends_still_ping_while_a_game_runs() {
   with_plugin(|app| {
      signs_in(app, app.me(), &[5], &playing("Moon Garden"));
      assert!(!stays_quiet(app, 900, 5));
      assert!(stays_quiet(app, 901, 9));
   });
}
