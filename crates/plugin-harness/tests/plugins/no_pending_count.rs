use phoenix_runtime::Tweak::{
   HideFriendRequestCount,
   HideMessageRequestCount,
};
use plugin_harness::with_plugin;

#[test]
fn hides_both_counts_until_one_is_switched_off() {
   with_plugin(|app| {
      assert_eq!(app.tweaks(), [
         HideFriendRequestCount,
         HideMessageRequestCount
      ]);

      app.set("friendRequests", false);
      assert_eq!(app.tweaks(), [HideMessageRequestCount]);
   });
}
