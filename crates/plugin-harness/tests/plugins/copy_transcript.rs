use phoenix_runtime::WhereInMenu;
use plugin_harness::{
   App,
   Message,
   with_plugin,
};
use serde_json::{
   Value,
   json,
};

const FROM_HERE: u32 = 0;
const BEFORE_HERE: u32 = 1;

fn said(id: u64, text: &str) -> Value {
   let author = json!({ "id": "2", "username": "someone" });
   json!({ "id": id.to_string(), "content": text, "author": author })
}

fn copied_words(app: &App, child: u32) -> Vec<String> {
   let newest_first = json!([said(903, "three"), said(902, "two"), said(901, "one")]);
   app.answers("GET /channels/*/messages", newest_first);
   let picked = Message::new(900).channel(500).text("picked");
   app.row(WhereInMenu::Message).press_child(child, &picked);
   let copied = app.copied().concat();
   let lines = copied.lines().filter(|line| line.starts_with('['));
   let words = lines.filter_map(|line| line.rsplit(' ').next());
   words.map(str::to_owned).collect()
}

#[test]
fn a_conversation_is_copied_from_the_oldest_to_the_newest() {
   with_plugin(|app| {
      assert_eq!(copied_words(app, FROM_HERE), [
         "picked", "one", "two", "three"
      ]);
   });
}

#[test]
fn what_came_before_ends_with_the_picked_message() {
   with_plugin(|app| {
      assert_eq!(copied_words(app, BEFORE_HERE), [
         "one", "two", "three", "picked"
      ]);
   });
}
