use phoenix_runtime::WhereInMenu;
use plugin_harness::{
   Message,
   with_plugin,
};

#[test]
fn a_covered_link_is_revealed() {
   with_plugin(|app| {
      let message = Message::new(900).text("see ||https://example.com/page||");
      app.row(WhereInMenu::Message).press(&message);
      let shown = app.late_update().expect("the message changes");
      assert_eq!(shown.at("/content"), "see https://example.com/page");
      assert_eq!(app.toasts(), ["Spoiler revealed"]);
   });
}
