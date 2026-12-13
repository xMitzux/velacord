use plugin_harness::{
   App,
   User,
   scenario,
};
use serde_json::json;

fn blocked(app: &App) -> User {
   let old = app.user();
   old.block();
   app.restart();
   old
}

fn bodies(app: &App) -> Vec<String> {
   app.banners()
      .into_iter()
      .filter(|banner| banner.title == "Someone you blocked may be back")
      .map(|banner| banner.body)
      .collect()
}

scenario!(warns_when_a_lookalike_of_a_blocked_person_messages_you, |app| {
   let old = blocked(app);
   let new = app.user();
   app.dispatch("MESSAGE_CREATE", &json!({
      "id": "900",
      "channel_id": "5",
      "content": "hey it's me again",
      "author": { "id": new.id().to_string(), "username": old.username() },
   }));

   let bodies = bodies(app);
   assert_eq!(bodies.len(), 1, "{bodies:?}");
   assert!(bodies[0].contains("messaged you"), "{bodies:?}");
});

scenario!(warns_about_a_friend_request_from_a_lookalike, |app| {
   let old = blocked(app);
   let new = app.user();
   app.dispatch("RELATIONSHIP_ADD", &json!({
      "id": new.id().to_string(),
      "type": 3,
      "user": { "id": new.id().to_string(), "username": old.username() },
   }));

   let bodies = bodies(app);
   assert_eq!(bodies.len(), 1, "{bodies:?}");
   assert!(bodies[0].contains("sent you a friend request"), "{bodies:?}");
});

scenario!(stays_quiet_for_someone_with_a_different_name, |app| {
   blocked(app);
   let new = app.user();
   app.dispatch("MESSAGE_CREATE", &json!({
      "id": "900",
      "channel_id": "5",
      "content": "hello",
      "author": { "id": new.id().to_string(), "username": "totally_new_person" },
   }));

   assert!(bodies(app).is_empty());
});
