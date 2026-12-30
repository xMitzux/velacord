use phoenix_runtime::Decoration;
use plugin_harness::{
   App,
   with_plugin,
};

fn server_with(app: &App, members: u64, online: u64) -> u64 {
   let server = app.world().with_new_server();
   app.world().server(server).counted = (members, online);
   server
}

fn tooltip(app: &App, server: u64) -> Vec<String> {
   app.drawn(Decoration::ServerTooltip, server)
}

#[test]
fn draws_who_is_online_and_how_many_members() {
   with_plugin(|app| {
      let servers = [server_with(app, 12_345, 678), server_with(app, 0, 0)];
      assert_eq!(servers.map(|server| tooltip(app, server)), [
         ["678  12,345"],
         ["0  0"]
      ]);
   });
}

#[test]
fn groups_digits_the_way_the_language_does() {
   with_plugin(|app| {
      app.world().locale = Some("de".to_owned());
      let server = server_with(app, 12_345, 678);
      assert_eq!(tooltip(app, server), ["678  12.345"]);
   });
}
