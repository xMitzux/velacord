use plugin_harness::with_plugin;

#[test]
fn hides_the_buttons_that_are_switched_on() {
   with_plugin(|app| {
      assert_eq!(app.hidden(), ["composer.gift"]);

      app.set("voice", true);
      app.set("gift", false);
      assert_eq!(app.hidden(), ["Record Voice Message"]);
   });
}
