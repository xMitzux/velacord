use plugin_harness::with_plugin;

const BACK: &str = "omw=>on my way";

#[test]
fn replaces_a_literal() {
   with_plugin(|app| {
      app.set("rules", BACK);
      assert_eq!(app.send("omw to you").as_deref(), Some("on my way to you"));
   });
}

#[test]
fn replaces_by_regex() {
   with_plugin(|app| {
      app.set("rules", "/gr[ae]y/gi=>silver");
      assert_eq!(
         app.send("Gray or grey").as_deref(),
         Some("silver or silver")
      );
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
      assert_eq!(app.toasts(), ["1 of your rules can't be read as a regex"]);
      assert_eq!(app.send("omw").as_deref(), Some("on my way"));
   });
}
