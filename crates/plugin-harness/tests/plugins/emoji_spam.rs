use std::time::Duration;

use phoenix_runtime::WhereInMenu;
use plugin_harness::{
   App,
   Message,
   with_plugin,
};

const FIRE: &str = "PUT /channels/500/messages/900/reactions/%F0%9F%94%A5/@me";
const SKULL: &str = "PUT /channels/500/messages/900/reactions/%F0%9F%92%80/@me";
const SUPER_FIRE: &str = "PUT /channels/500/messages/900/reactions/%F0%9F%94%A5/@me?type=1";

fn react(app: &App, series: &str) {
   app.set("series", series);
   app.row(WhereInMenu::Message)
      .press_child(0, &Message::new(900).channel(500));
   app.wait(Duration::from_millis(600));
}

#[test]
fn adds_a_series_one_reaction_at_a_time() {
   with_plugin(|app| {
      app.returns(FIRE, 204);
      app.returns(SKULL, 204);
      react(app, "Doom: 🔥💀");
      assert_eq!(app.requests(), [FIRE, SKULL]);
      assert!(app.toasts().is_empty());
   });
}

#[test]
fn sends_super_reactions_for_a_line_starting_with_a_bang() {
   with_plugin(|app| {
      app.returns(SUPER_FIRE, 204);
      react(app, "!Doom: 🔥");
      assert_eq!(app.requests(), [SUPER_FIRE]);
   });
}

#[test]
fn stops_at_the_reaction_discord_refuses() {
   with_plugin(|app| {
      app.returns(FIRE, 403);
      react(app, "Doom: 🔥💀");
      assert_eq!(app.requests(), [FIRE]);
      assert_eq!(app.toasts(), ["1 of 2 went through, then: HTTP 403"]);
   });
}
