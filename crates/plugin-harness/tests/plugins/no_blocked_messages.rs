use plugin_harness::{
   App,
   Message,
   with_plugin,
};
use serde_json::json;

const THEM: u64 = 77;
const BLOCKED: (u64, bool) = (2, false);
const IGNORED: (u64, bool) = (0, true);

fn now_is(app: &App, event: &'static str, (kind, ignored): (u64, bool)) {
   let bond = json!({ "id": THEM.to_string(), "type": kind, "user_ignored": ignored });
   app.happens((event, bond));
}

fn reaches_me(app: &App) -> bool {
   app.passes_on(&Message::new(900).author(THEM)).is_some()
}

#[test]
fn keeps_a_blocked_user_out_until_unblocked() {
   with_plugin(|app| {
      now_is(app, "RELATIONSHIP_ADD", BLOCKED);
      assert!(!reaches_me(app));

      now_is(app, "RELATIONSHIP_REMOVE", (0, false));
      assert!(reaches_me(app));
   });
}

#[test]
fn keeps_an_ignored_user_out_unless_switched_off() {
   with_plugin(|app| {
      now_is(app, "RELATIONSHIP_ADD", IGNORED);
      assert!(!reaches_me(app));

      app.set("applyToIgnored", false);
      assert!(reaches_me(app));
   });
}
