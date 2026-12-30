use phoenix_runtime::WhereInMenu;
use plugin_harness::{
   App,
   Message,
   Page,
   with_plugin,
};

fn raw<'app>(app: &'app App, text: &str) -> Page<'app> {
   app.row(WhereInMenu::Message)
      .press(&Message::new(900).text(text));
   app.page()
}

#[test]
fn opens_a_page_with_the_raw_text() {
   with_plugin(|app| {
      let page = raw(app, "**hi**");
      let buttons = [
         "Copy the text as written",
         "Copy the JSON",
         "Copy message ID",
      ];
      assert_eq!(page.buttons(), buttons);
      assert_eq!(page.title(), "Raw message from someone");
      assert!(page.texts().contains(&"**hi**"));
   });
}

#[test]
fn copies_the_message_id() {
   with_plugin(|app| {
      raw(app, "**hi**").press("Copy message ID");
      assert_eq!(app.copied(), ["900"]);
      assert_eq!(app.toasts(), ["The message ID is copied"]);
   });
}

#[test]
fn offers_no_raw_text_for_a_message_without_any() {
   with_plugin(|app| assert_eq!(raw(app, "").buttons(), ["Copy the JSON", "Copy message ID"]));
}
