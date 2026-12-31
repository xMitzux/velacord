use phoenix_runtime::WhereInMenu;
use plugin_harness::{
   On,
   with_plugin,
};

#[test]
fn copies_the_mention_of_channels_but_not_of_group_chats() {
   with_plugin(|app| {
      let server = app.world().with_new_server();
      let room = app.world().with_new_channel(server);
      let group = app.world().open_group();
      app.restart();
      let row = app.row(WhereInMenu::Channel);
      assert!(row.shows_on(On::Channel(room)));
      assert!(!row.shows_on(On::Channel(group)));
   });
}
