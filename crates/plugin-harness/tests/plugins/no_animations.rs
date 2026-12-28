use phoenix_runtime::Tweak;
use plugin_harness::with_plugin;

#[test]
fn stops_the_message_fade_until_switched_off() {
   with_plugin(|app| {
      assert_eq!(app.tweaks(), [Tweak::NoAnimationMessageFade]);

      app.set("messageFade", false);
      assert_eq!(app.tweaks(), []);
   });
}
