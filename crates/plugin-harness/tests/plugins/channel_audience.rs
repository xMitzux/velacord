use phoenix_runtime::WhereInMenu;
use plugin_harness::{
   On,
   with_plugin,
};

#[test]
fn stays_out_of_the_menu_of_group_chats() {
   with_plugin(|app| {
      let server = app.world().with_new_server();
      let room = app.world().with_new_channel(server);
      let group = app.world().open_group();
      app.restart();
      if !app.has_row(WhereInMenu::Channel) {
         return;
      }
      let row = app.row(WhereInMenu::Channel);
      assert!(row.shows_on(On::Channel(room)));
      assert!(!row.shows_on(On::Channel(group)));
   });
}
