use plugin_harness::{
   App,
   Message,
   with_plugin,
};
use serde_json::json;

const ADULT: u64 = 500;
const PLAIN: u64 = 501;
const SPOILER: u64 = 1 << 3;

fn blurred_in(app: &App, channel: u64) -> Vec<String> {
   app.happens((
      "CHANNEL_CREATE",
      json!({ "id": ADULT.to_string(), "nsfw": true }),
   ));
   let media = Message::new(900)
      .channel(channel)
      .file("photo.png")
      .file("clip.mp4")
      .file("notes.txt");
   let shown = app.send_in(&media).expect("Discord lets the message in");

   let names = shown.each("/attachments", "filename");
   assert_eq!(names, ["photo.png", "clip.mp4", "notes.txt"]);
   let flags = shown
      .each("/attachments", "flags")
      .into_iter()
      .map(|flags| flags.as_u64().unwrap_or(0));
   names
      .into_iter()
      .zip(flags)
      .filter(|(_, flags)| flags & SPOILER != 0)
      .filter_map(|(name, _)| name.as_str().map(str::to_owned))
      .collect()
}

#[test]
fn spoilers_media_in_an_age_restricted_channel() {
   with_plugin(|app| assert_eq!(blurred_in(app, ADULT), ["photo.png", "clip.mp4"]));
}

#[test]
fn leaves_other_channels_alone() {
   with_plugin(|app| assert!(blurred_in(app, PLAIN).is_empty()));
}

#[test]
fn leaves_the_kinds_that_are_switched_off() {
   with_plugin(|app| {
      app.set("blurVideos", false);
      assert_eq!(blurred_in(app, ADULT), ["photo.png"]);
   });
}

#[test]
fn covers_a_link_with_a_picture() {
   with_plugin(|app| {
      app.happens((
         "CHANNEL_CREATE",
         json!({ "id": ADULT.to_string(), "nsfw": true }),
      ));
      let link = "https://example.com/cat.gif";
      let message = Message::new(901).channel(ADULT).text(link).picture(link);
      let shown = app.send_in(&message).expect("Discord lets the message in");
      let text = shown.at("/content").as_str().unwrap_or_default();
      assert_eq!(text.matches("||").count(), 2, "{text}");
      assert!(text.contains(link));
   });
}
