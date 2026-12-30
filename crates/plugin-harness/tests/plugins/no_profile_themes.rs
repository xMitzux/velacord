use plugin_harness::{
   App,
   Message,
   with_plugin,
};

fn frame_stays(app: &App, author: u64) -> bool {
   let shown = app.send_in(&Message::new(900).author(author).framed());
   let shown = shown.expect("Discord lets the message in");
   shown.maybe("/author/avatar_decoration_data").is_some()
}

#[test]
fn strips_the_decoration_from_someone_else() {
   with_plugin(|app| assert!(!frame_stays(app, app.me() + 1)));
}

#[test]
fn keeps_my_own_decoration_unless_switched_off() {
   with_plugin(|app| {
      assert!(frame_stays(app, app.me()));

      app.set("keepOwn", false);
      assert!(!frame_stays(app, app.me()));
   });
}
