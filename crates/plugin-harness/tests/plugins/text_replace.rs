use plugin_harness::with_plugin;

const BACK: &str = "brb=>be right back";

#[test]
fn replaces_a_literal() {
   with_plugin(|app| {
      app.set("rules", BACK);
      assert_eq!(app.send("brb in 5").as_deref(), Some("be right back in 5"));
   });
}

#[test]
fn replaces_by_regex() {
   with_plugin(|app| {
      app.set("rules", "/colou?r/gi=>hue");
      assert_eq!(app.send("Color and colour").as_deref(), Some("hue and hue"));
   });
}

#[test]
fn keeps_a_message_no_rule_matches() {
   with_plugin(|app| {
      app.set("rules", BACK);
      assert_eq!(app.send("hello").as_deref(), Some("hello"));
   });
}

#[test]
fn counts_rules_that_do_not_compile() {
   with_plugin(|app| {
      app.set("rules", &*format!("/(/=>oops\n{BACK}"));
      assert_eq!(app.toasts(), ["1 rule(s) have an invalid regex"]);
      assert_eq!(app.send("brb").as_deref(), Some("be right back"));
   });
}
