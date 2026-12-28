use phoenix_runtime::Tweak;
use plugin_harness::with_plugin;

#[test]
fn plays_at_half_until_set_and_never_below_silent() {
   with_plugin(|app| {
      assert_eq!(app.tweaks(), [Tweak::SoundVolume(50)]);
      for (chosen, played) in [(12.4, 12), (-3.0, 0)] {
         app.set("volume", chosen);
         assert_eq!(app.tweaks(), [Tweak::SoundVolume(played)]);
      }
   });
}
