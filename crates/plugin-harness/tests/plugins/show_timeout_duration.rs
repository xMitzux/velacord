use phoenix_runtime::Decoration;
use plugin_harness::{
   App,
   Message,
   with_plugin,
};

fn marks(app: &App, timed_out_until: Option<&str>) -> usize {
   let (server, person) = {
      let mut world = app.world();
      let (server, person) = (world.with_new_server(), world.add_person());
      world.add_member(server, person).timed_out_until = timed_out_until.map(str::to_owned);
      (server, person)
   };
   app.happens(&Message::new(900).author(person).server(server));
   app.drawn(Decoration::HeaderOfMessage, 900).len()
}

#[test]
fn reads_a_timeout_from_the_cache() {
   with_plugin(|app| assert_eq!(marks(app, Some("2099-01-01T00:00:00.000000+00:00")), 1));
}

#[test]
fn leaves_a_member_who_is_not_timed_out_alone() {
   with_plugin(|app| assert_eq!(marks(app, None), 0));
}
