use phoenix_runtime::Decoration;
use plugin_harness::{
   App,
   username,
   with_plugin,
};

fn shown_as(app: &App, name: &str) -> u64 {
   let mut world = app.world();
   let person = world.add_person();
   world.person(person).shown_as = Some(name.to_owned());
   person
}

fn after_name(app: &App, person: u64) -> Vec<String> {
   app.drawn(Decoration::MemberName, person)
}

#[test]
fn shows_the_username_of_someone_with_a_nickname() {
   with_plugin(|app| {
      let person = app.world().add_person();
      let server = app.world().add_server();
      app.world().add_member(server, person).nick = Some("Nick".to_owned());
      assert_eq!(after_name(app, person), [username(person)]);
   });
}

#[test]
fn shows_the_username_of_someone_with_a_display_name() {
   with_plugin(|app| {
      let person = shown_as(app, "Someone Else");
      assert_eq!(after_name(app, person), [username(person)]);
   });
}

#[test]
fn shows_a_matching_username_only_when_set_to() {
   with_plugin(|app| {
      let person = app.world().add_person();
      app.world().person(person).shown_as = Some(username(person).to_uppercase());
      assert!(after_name(app, person).is_empty());

      app.set("always", true);
      assert_eq!(after_name(app, person), [username(person)]);
   });
}

#[test]
fn writes_the_username_in_the_style_picked() {
   with_plugin(|app| {
      let person = shown_as(app, "Someone Else");
      app.set("style", "at");
      assert_eq!(after_name(app, person), [format!("@{}", username(person))]);
   });
}

#[test]
fn leaves_the_member_list_alone_when_switched_off() {
   with_plugin(|app| {
      let person = shown_as(app, "Someone Else");
      app.set("memberList", false);
      assert!(after_name(app, person).is_empty());
   });
}
