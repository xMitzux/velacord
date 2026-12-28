use phoenix_runtime::MenuTarget;
use plugin_harness::{
   App,
   Message,
   Page,
   with_plugin,
};

fn raw<'app>(app: &'app App, text: &str) -> Page<'app> {
   app.row(MenuTarget::Message)
      .press(&Message::new(900).text(text));
   app.page()
}

#[test]
fn opens_a_page_with_the_raw_text() {
   with_plugin(|app| {
      let page = raw(app, "**hi**");
      assert_eq!(page.title(), "View Raw · someone");
      assert!(page.texts().contains(&"**hi**"));
      assert_eq!(page.buttons(), [
         "Copy raw message",
         "Copy raw JSON",
         "Copy message ID"
      ]);
   });
}

#[test]
fn copies_the_message_id() {
   with_plugin(|app| {
      raw(app, "**hi**").press("Copy message ID");
      assert_eq!(app.copied(), ["900"]);
      assert_eq!(app.toasts(), ["Copied message ID"]);
   });
}

#[test]
fn offers_no_raw_text_for_a_message_without_any() {
   with_plugin(|app| assert_eq!(raw(app, "").buttons(), ["Copy raw JSON", "Copy message ID"]));
}
