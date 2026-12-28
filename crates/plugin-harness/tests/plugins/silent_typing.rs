use plugin_harness::{
   App,
   with_plugin,
};

fn typing_leaves(app: &App) -> bool {
   app.leaves("/channels/1/typing", b"").is_some()
}

#[test]
fn keeps_typing_from_discord() {
   with_plugin(|app| assert!(!typing_leaves(app)));
}

#[test]
fn shows_typing_again_when_switched_off() {
   with_plugin(|app| {
      app.set("enabled", false);
      assert!(typing_leaves(app));
   });
}
