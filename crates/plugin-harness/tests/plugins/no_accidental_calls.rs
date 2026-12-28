use plugin_harness::with_plugin;

#[test]
fn hides_both_call_buttons_until_one_is_switched_off() {
   with_plugin(|app| {
      let mut hidden = app.hidden();
      hidden.sort_unstable();
      assert_eq!(hidden, ["dm.call", "dm.video"]);

      app.set("video", false);
      assert_eq!(app.hidden(), ["dm.call"]);
   });
}
