use phoenix_runtime::WhereInMenu;
use plugin_harness::{
   App,
   Message,
   with_plugin,
};

const SUPPRESSED: u64 = 1 << 2;

fn with_embed() -> Message {
   Message::new(900).channel(500).link("https://example.com/")
}

fn without_embed() -> Message {
   Message::new(900).channel(500).flags(SUPPRESSED)
}

fn press(app: &App, message: &Message, status: u16, flags_sent: u64) -> Vec<String> {
   app.returns("PATCH /channels/500/messages/900", status);
   app.row(WhereInMenu::Message).press(message);
   let request = format!("PATCH /channels/500/messages/900 {{\"flags\":{flags_sent}}}");
   assert_eq!(app.requests(), [request]);
   app.toasts()
}

#[test]
fn shows_only_where_embeds_can_change() {
   with_plugin(|app| {
      let row = app.row(WhereInMenu::Message);
      assert!(row.shows_on(&with_embed()) && row.shows_on(&without_embed()));
      assert!(!row.shows_on(&Message::new(902)));
   });
}

#[test]
fn suppresses_embeds() {
   with_plugin(|app| {
      let toasts = press(app, &with_embed(), 200, SUPPRESSED);
      assert_eq!(toasts, ["Embeds suppressed"]);
   });
}

#[test]
fn shows_suppressed_embeds_again() {
   with_plugin(|app| {
      assert_eq!(press(app, &without_embed(), 200, 0), [
         "Embeds unsuppressed"
      ])
   });
}

#[test]
fn says_when_permission_is_missing() {
   with_plugin(|app| {
      let toasts = press(app, &with_embed(), 403, SUPPRESSED);
      assert_eq!(toasts, [
         "The embeds stayed as they were (missing permission)"
      ]);
   });
}
