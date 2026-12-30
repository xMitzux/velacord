use plugin_harness::{
   App,
   Message,
   with_plugin,
};

fn leaves_as(app: &App, text: &str, sent: &str) {
   assert_eq!(app.send(text).as_deref(), Some(sent));
}

#[test]
fn strips_trackers_every_site_uses() {
   with_plugin(|app| {
      leaves_as(
         app,
         "https://example.com/post?utm_source=mail&id=3",
         "https://example.com/post?id=3",
      )
   });
}

#[test]
fn strips_a_share_id_only_where_it_tracks() {
   with_plugin(|app| {
      leaves_as(
         app,
         "https://x.com/velacord/status/1?s=20&t=abc",
         "https://x.com/velacord/status/1",
      );
      leaves_as(
         app,
         "https://youtu.be/abc?t=42&si=xyz",
         "https://youtu.be/abc?t=42",
      );
   });
}

#[test]
fn keeps_a_link_with_nothing_to_strip() {
   with_plugin(|app| {
      leaves_as(
         app,
         "see https://example.com/post?id=3",
         "see https://example.com/post?id=3",
      )
   });
}

#[test]
fn strips_trackers_from_a_message_someone_else_sent() {
   with_plugin(|app| {
      let tracked = Message::new(900).text("https://example.com/post?utm_source=mail&id=3");
      let shown = app.send_in(&tracked).expect("Discord lets the message in");
      assert_eq!(shown.at("/content"), "https://example.com/post?id=3");
   });
}
