use phoenix_runtime::Decoration;
use plugin_harness::{
   App,
   Message,
   with_plugin,
};
use serde_json::json;

const HERE: u64 = 500;
const ELSEWHERE: u64 = 501;

fn types(app: &App, person: u64) {
   let typing = json!({ "user_id": person.to_string(), "channel_id": HERE.to_string() });
   app.happens(("TYPING_START", typing));
}

fn dots(app: &App, channel: u64) -> usize {
   app.drawn(Decoration::ChannelEnd, channel).len()
}

#[test]
fn draws_dots_until_the_typist_sends() {
   with_plugin(|app| {
      let typist = app.world().add_person();
      types(app, typist);
      assert_eq!([dots(app, HERE), dots(app, ELSEWHERE)], [1, 0]);

      app.happens(&Message::new(900).channel(HERE).author(typist));
      assert_eq!(dots(app, HERE), 0);
   });
}

#[test]
fn ignores_my_own_typing() {
   with_plugin(|app| {
      types(app, app.me());
      assert_eq!(dots(app, HERE), 0);
   });
}
