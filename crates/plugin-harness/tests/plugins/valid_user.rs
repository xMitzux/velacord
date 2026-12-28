use plugin_harness::{
   App,
   Json,
   Message,
   with_plugin,
};
use serde_json::json;

const WRITER: u64 = 100_000_000_000_000_001;
const STRANGER: u64 = 100_000_000_000_000_002;
const PROFILE: &str = "GET /users/100000000000000002/profile";

fn mentioned(message: &Json) -> Vec<u64> {
   let ids = message.each("/mentions", "id").into_iter();
   ids.map(|id| id.as_str().and_then(|id| id.parse().ok()).expect("an ID"))
      .collect()
}

fn mention(app: &App, people: &[u64]) -> Vec<u64> {
   let text = people
      .iter()
      .map(|person| format!("<@{person}> "))
      .collect::<String>();
   let shown = app.passes_on(&Message::new(901).text(text.trim_end()));
   mentioned(&shown.expect("Discord takes the message"))
}

fn asked_once_for_the_stranger(app: &App) {
   let query = "with_mutual_guilds=false&with_mutual_friends=false";
   assert_eq!(app.requests(), [format!("{PROFILE}?{query}")]);
}

#[test]
fn names_someone_who_wrote_earlier() {
   with_plugin(|app| {
      let earlier = app.passes_on(&Message::new(900).author(WRITER).text("hi"));
      assert!(earlier.is_some());

      assert_eq!(mention(app, &[WRITER]), [WRITER]);
      assert!(app.requests().is_empty());
   });
}

#[test]
fn fetches_someone_unknown_then_updates_the_message() {
   with_plugin(|app| {
      let stranger = json!({ "id": STRANGER.to_string(), "username": "stranger" });
      app.answers(PROFILE, json!({ "user": stranger }));
      assert!(mention(app, &[STRANGER]).is_empty());

      let update = app.late_update().expect("the plugin updates the message");
      assert_eq!(mentioned(&update), [STRANGER]);
      assert_eq!(mention(app, &[STRANGER]), [STRANGER]);
      asked_once_for_the_stranger(app);
   });
}

#[test]
fn asks_once_for_someone_discord_does_not_know() {
   with_plugin(|app| {
      app.returns(PROFILE, 404);
      assert!(mention(app, &[STRANGER]).is_empty());
      assert!(app.late_update().is_none());
      assert!(mention(app, &[STRANGER]).is_empty());
      asked_once_for_the_stranger(app);
   });
}

#[test]
fn asks_for_nobody_in_a_message_that_mentions_many() {
   with_plugin(|app| {
      let many = [STRANGER, STRANGER + 1, STRANGER + 2, STRANGER + 3];
      assert!(mention(app, &many).is_empty());
      assert!(app.requests().is_empty());
   });
}
