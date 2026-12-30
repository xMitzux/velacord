use phoenix_runtime::{
   ButtonSpot,
   Tweak,
};
use plugin_harness::with_plugin;

#[test]
fn collapses_the_channel_list_and_brings_it_back() {
   with_plugin(|app| {
      let states = [
         ("Close the Channel List", vec![]),
         ("Open the Channel List", vec![Tweak::CollapseChannels]),
      ];
      for (label, tweaks) in states.iter().cycle().take(3) {
         let button = app.button(ButtonSpot::HeaderActions);
         assert_eq!((button.label(), &app.tweaks()), (*label, tweaks));
         button.press();
      }
   });
}
