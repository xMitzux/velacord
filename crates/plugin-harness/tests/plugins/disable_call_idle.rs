use phoenix_runtime::Tweak;
use plugin_harness::with_plugin;

#[test]
fn keeps_both_kinds_of_call_until_one_is_switched_off() {
   with_plugin(|app| {
      assert_eq!(app.tweaks(), [Tweak::KeepDmCalls, Tweak::NoAfkMove]);

      app.set("guildAfk", false);
      assert_eq!(app.tweaks(), [Tweak::KeepDmCalls]);
   });
}
