use phoenix_runtime::WhereInMenu;
use plugin_harness::{
   Message,
   with_plugin,
};

const PAGE: &str = "https://example.com/page";

#[test]
fn a_link_preview_comes_back_when_it_is_shown_again() {
   with_plugin(|app| {
      let message = Message::new(900).text("look").link(PAGE);
      app.row_called(WhereInMenu::Message, "Hide media")
         .press(&message);
      app.happens(&Message::new(901).text("later"));

      let hidden = Message::new(900).text("look");
      app.row_called(WhereInMenu::Message, "Show media")
         .press(&hidden);
      let shown = app.late_update().expect("the message changes");
      assert_eq!(shown.at("/embeds/0/url"), PAGE);
      assert_eq!(app.toasts(), [
         "Media hidden on your screen",
         "Media shown again"
      ]);
   });
}
