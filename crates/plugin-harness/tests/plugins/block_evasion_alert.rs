use plugin_harness::{
   App,
   Bond,
   username,
   with_plugin,
};
use serde_json::json;

fn block_someone(app: &App) -> String {
   let old = app.world().add_person();
   app.world().person(old).bond = Some(Bond::Blocked);
   app.restart();
   username(old)
}

fn alerts(app: &App) -> Vec<String> {
   let banners = app.banners().into_iter();
   let banners = banners.filter(|banner| banner.title == "Someone you blocked may be back");
   banners.map(|banner| banner.body).collect()
}

fn writes(app: &App, name: &str, text: &str) {
   let id = app.world().add_person().to_string();
   app.happens((
      "MESSAGE_CREATE",
      json!({
         "id": "900",
         "channel_id": "5",
         "content": text,
         "author": { "id": id, "username": name },
      }),
   ));
}

#[test]
fn warns_when_a_lookalike_of_a_blocked_person_messages_you() {
   with_plugin(|app| {
      let name = block_someone(app);
      writes(app, &name, "hey it's me again");

      let alerts = alerts(app);
      assert_eq!(alerts.len(), 1, "{alerts:?}");
      assert!(alerts[0].contains("messaged you"), "{alerts:?}");
   });
}

#[test]
fn warns_about_a_friend_request_from_a_lookalike() {
   with_plugin(|app| {
      let name = block_someone(app);
      let id = app.world().add_person().to_string();
      let user = json!({ "id": id, "username": name });
      app.happens((
         "RELATIONSHIP_ADD",
         json!({ "id": id, "type": 3, "user": user }),
      ));

      let alerts = alerts(app);
      assert_eq!(alerts.len(), 1, "{alerts:?}");
      assert!(
         alerts[0].contains("sent you a friend request"),
         "{alerts:?}"
      );
   });
}

#[test]
fn stays_quiet_for_someone_with_a_different_name() {
   with_plugin(|app| {
      block_someone(app);
      writes(app, "totally_new_person", "hello");
      assert!(alerts(app).is_empty());
   });
}
