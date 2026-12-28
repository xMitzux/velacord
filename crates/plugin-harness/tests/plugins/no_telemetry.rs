use plugin_harness::{
   App,
   with_plugin,
};

const ANALYTICS: &str = "/science";
const METRICS: &str = "/metrics/v2";

fn leaves(app: &App, path: &str) -> bool {
   app.leaves(path, b"{}").is_some()
}

#[test]
fn keeps_analytics_and_metrics_from_discord() {
   with_plugin(|app| {
      assert!(!leaves(app, ANALYTICS) && !leaves(app, METRICS));
      assert!(leaves(app, "/channels/1/typing"));
   });
}

#[test]
fn lets_through_what_is_switched_off() {
   with_plugin(|app| {
      app.set("metrics", false);
      assert!(!leaves(app, ANALYTICS) && leaves(app, METRICS));
   });
}
