use plugin_harness::{
   App,
   scenario,
};
use serde_json::json;

fn check(app: &App) -> Vec<String> {
   let them = app.user();
   app.user_action().press(them);
   app.toasts()
}

scenario!(says_blocked_when_the_profile_comes_back_empty, |app| {
   app.answer("/users/", 200, &json!({ "user": { "id": "2" }, "user_profile": null }));

   assert_eq!(check(app), ["It looks like they blocked you"]);
});

scenario!(says_not_blocked_when_the_profile_is_there, |app| {
   app.answer("/users/", 200, &json!({ "user": { "id": "2" }, "user_profile": { "bio": "" } }));

   assert_eq!(check(app), ["It doesn't look like they blocked you"]);
});

scenario!(says_it_could_not_check_on_an_error, |app| {
   app.answer("/users/", 500, &json!({}));

   assert_eq!(check(app), ["Couldn't check this person right now. Please try again."]);
});
