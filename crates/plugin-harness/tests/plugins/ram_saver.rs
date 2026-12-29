use std::time::Duration;

use phoenix_runtime::{
   ButtonSpot,
   MemoryUse,
};
use plugin_harness::with_plugin;

#[test]
fn programs_started_from_discord_do_not_count() {
   with_plugin(|app| {
      app.uses_memory(MemoryUse {
         window_mb: 186,
         total_mb:  1017,
      });
      app.restart();
      let button = app.button(ButtonSpot::ServerList);
      assert_eq!(button.label(), "186 MB");
      button.press();
      app.wait(Duration::from_secs(2));
      assert_eq!(app.button(ButtonSpot::ServerList).label(), "186 MB");
      assert_eq!(app.toasts(), [
         "Discord: 186 MB \u{2192} 186 MB (nothing to free right now)"
      ]);
   });
}
