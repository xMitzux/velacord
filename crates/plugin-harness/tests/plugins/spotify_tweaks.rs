use phoenix_runtime::Tweak::{
   SpotifyKeepActivityWhenIdle,
   SpotifyKeepPlayingInVoice,
};
use plugin_harness::with_plugin;

#[test]
fn holds_both_tweaks_until_one_is_switched_off() {
   with_plugin(|app| {
      assert_eq!(app.tweaks(), [
         SpotifyKeepActivityWhenIdle,
         SpotifyKeepPlayingInVoice
      ]);

      app.set("keepPlayingInVoice", false);
      assert_eq!(app.tweaks(), [SpotifyKeepActivityWhenIdle]);
   });
}
