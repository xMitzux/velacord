use plugin_harness::{
   App,
   Message,
   with_plugin,
};

fn shown(app: &App, text: &str) -> String {
   let shown = app.send_in(&Message::new(900).text(text));
   let shown = shown.expect("Discord lets the message in");
   shown.at("/content").as_str().unwrap_or_default().to_owned()
}

fn covers(app: &App, text: &str) {
   let shown = shown(app, text);
   assert_eq!(shown.matches("||").count(), 2, "{shown}");
}

#[test]
fn covers_a_message_with_a_trigger_word() {
   with_plugin(|app| {
      app.set("flagged", "spider");
      covers(app, "a spider");
      assert_eq!(shown(app, "a bird"), "a bird");
   });
}

#[test]
fn covers_a_message_that_ends_with_a_link() {
   with_plugin(|app| {
      app.set("flagged", "spider");
      covers(app, "a spider https://example.com/page");
   });
}

#[test]
fn covers_a_word_next_to_a_link() {
   with_plugin(|app| {
      app.set("flagged", "spider");
      app.set("cover", "words");
      covers(app, "a spider https://example.com/page");
   });
}

#[test]
fn covers_a_word_inside_a_link() {
   with_plugin(|app| {
      app.set("flagged", "spider");
      app.set("cover", "words");
      covers(app, "look https://example.com/spider");
      covers(app, "look https://spider.example.com/page");
   });
}
