use plugin_harness::{
   Message,
   with_plugin,
};

#[test]
fn covers_a_link_with_a_picture_from_a_stranger() {
   with_plugin(|app| {
      let link = "https://example.com/cat.gif";
      let message = Message::new(900).private().text(link).picture(link);
      let shown = app.send_in(&message).expect("Discord lets the message in");
      let text = shown.at("/content").as_str().unwrap_or_default();
      assert_eq!(text.matches("||").count(), 2, "{text}");
   });
}
