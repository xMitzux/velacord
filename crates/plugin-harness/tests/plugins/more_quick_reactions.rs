use phoenix_runtime::Tweak;
use plugin_harness::with_plugin;

#[test]
fn shows_five_until_set_and_at_most_twenty() {
   with_plugin(|app| {
      assert_eq!(app.tweaks(), [Tweak::QuickReactions(5)]);
      for (chosen, shown) in [(8.0, 8), (99.0, 20)] {
         app.set("count", chosen);
         assert_eq!(app.tweaks(), [Tweak::QuickReactions(shown)]);
      }
   });
}
