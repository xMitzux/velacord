use phoenix_runtime::Decoration::{
   AuthorName,
   MemberName,
};
use plugin_harness::{
   App,
   Voice,
   with_plugin,
};

const SPEAKER: &str = "\u{1F50A}";
const STRUCK: &str = "\u{1F507}";

fn someone_in_voice(app: &App, muted: bool) -> u64 {
   let person = app.world().add_person();
   app.happens(Voice {
      person,
      channel: Some(500),
      muted,
      ..Voice::default()
   });
   person
}

#[test]
fn marks_someone_while_they_are_in_voice() {
   with_plugin(|app| {
      let person = someone_in_voice(app, false);
      for spot in [MemberName, AuthorName] {
         assert_eq!(app.drawn(spot, person), [SPEAKER], "{spot:?}");
      }

      app.happens(Voice {
         person,
         ..Voice::default()
      });
      assert!(app.drawn(MemberName, person).is_empty());
   });
}

#[test]
fn strikes_the_speaker_for_a_muted_microphone() {
   with_plugin(|app| {
      let person = someone_in_voice(app, true);
      assert_eq!(app.drawn(MemberName, person), [STRUCK]);
   });
}

#[test]
fn draws_only_where_it_is_switched_on() {
   with_plugin(|app| {
      let person = someone_in_voice(app, false);
      app.set("memberList", false);
      assert!(app.drawn(MemberName, person).is_empty());
      assert_eq!(app.drawn(AuthorName, person), [SPEAKER]);
   });
}
