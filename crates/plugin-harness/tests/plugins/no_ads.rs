use plugin_harness::with_plugin;

#[test]
fn hides_every_ad_until_one_is_switched_off() {
   with_plugin(|app| {
      assert_eq!(app.hidden(), [
         "dm.nitro",
         "dm.shop",
         "dm.quests",
         "composer.gift"
      ]);

      app.set("shop", false);
      assert_eq!(app.hidden(), ["dm.nitro", "dm.quests", "composer.gift"]);
   });
}
