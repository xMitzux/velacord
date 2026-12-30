use phoenix_runtime::WhereInMenu;
use plugin_harness::{
   App,
   with_plugin,
};
use serde_json::{
   Value,
   json,
};

const PROFILE: &str = "GET /users/*/profile";

fn check(app: &App) -> Vec<String> {
   let them = app.world().add_person();
   app.row(WhereInMenu::User).press(them);
   app.toasts()
}

fn profile(about: Value) -> Value {
   json!({ "user": { "id": "2" }, "user_profile": about })
}

#[test]
fn says_blocked_when_the_profile_comes_back_empty() {
   with_plugin(|app| {
      app.answers(PROFILE, profile(Value::Null));
      assert_eq!(check(app), ["It looks like they blocked you"]);
   });
}

#[test]
fn says_not_blocked_when_the_profile_is_there() {
   with_plugin(|app| {
      app.answers(PROFILE, profile(json!({ "bio": "" })));
      assert_eq!(check(app), ["It doesn't look like they blocked you"]);
   });
}

#[test]
fn says_it_could_not_check_on_an_error() {
   with_plugin(|app| {
      app.returns(PROFILE, 500);
      assert_eq!(check(app), [
         "Couldn't check this person right now. Please try again."
      ]);
   });
}
