use phoenix_runtime::{
   ButtonSpot,
   Tweak,
};
use plugin_harness::with_plugin;

#[test]
fn holds_super_reactions_until_switched_off() {
   with_plugin(|app| {
      assert_eq!(app.tweaks(), [Tweak::SuperReactions]);

      app.set("enabled", false);
      assert_eq!(app.tweaks(), []);
   });
}

#[test]
fn switches_off_from_the_chat_bar() {
   with_plugin(|app| {
      let label = || app.button(ButtonSpot::ComposerActions).label().to_owned();
      assert_eq!(label(), "Super reactions: on");

      app.button(ButtonSpot::ComposerActions).press();
      assert_eq!(label(), "Super reactions: off");
      assert_eq!(app.tweaks(), []);
   });
}
