use plugin_harness::{
   App,
   Message,
   with_plugin,
};
use serde_json::{
   Value,
   json,
};

const LOUD: &str = "YOU WON'T BELIEVE THIS";
const CALM: &str = "A Song From 1987";

const BRANDING: &str = "https://sponsor.ajay.app/api/branding";

fn crowd(votes: i64) -> Value {
   let title = json!({ "title": CALM, "original": false, "votes": votes, "locked": false });
   json!({ "titles": [title], "thumbnails": [] })
}

fn title(app: &App) -> String {
   let video = Message::new(900).video("https://www.youtube.com/watch?v=dQw4w9WgXcQ", LOUD);
   let at_once = app.passes_on(&video).expect("Discord takes the message");
   let shown = app.late_update().unwrap_or(at_once);
   assert_eq!(shown.each("/embeds", "title").len(), 1);
   shown
      .at("/embeds/0/title")
      .as_str()
      .unwrap_or_default()
      .to_owned()
}

#[test]
fn retitles_a_video_with_the_crowds_title() {
   with_plugin(|app| {
      app.answers(BRANDING, crowd(12));
      assert_eq!(title(app), CALM);
   });
}

#[test]
fn keeps_the_title_when_the_crowd_voted_it_down() {
   with_plugin(|app| {
      app.answers(BRANDING, crowd(-3));
      assert_eq!(title(app), LOUD);
   });
}

#[test]
fn keeps_the_title_when_switched_off() {
   with_plugin(|app| {
      app.offers(BRANDING, crowd(12));
      app.set("titles", false);
      assert_eq!(title(app), LOUD);
   });
}
