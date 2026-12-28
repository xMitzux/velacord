use plugin_harness::{
   App,
   Message,
   with_plugin,
};

fn gets_through(app: &App, text: &str) -> bool {
   app.passes_on(&Message::new(900).text(text)).is_some()
}

#[test]
fn keeps_a_message_with_a_blocked_word_from_discord() {
   with_plugin(|app| {
      app.set("blockedWords", "spoiler\nleak");
      assert!(!gets_through(app, "Huge SPOILER ahead"));
      assert!(gets_through(app, "nothing to see"));
   });
}

#[test]
fn matches_case_when_set_to() {
   with_plugin(|app| {
      app.set("blockedWords", "spoiler");
      app.set("caseSensitive", true);
      assert!(gets_through(app, "Huge SPOILER ahead"));
   });
}

#[test]
fn reads_the_words_as_regexes_when_set_to() {
   with_plugin(|app| {
      app.set("useRegex", true);
      app.set("blockedWords", "sp[o0]iler");
      assert!(!gets_through(app, "sp0iler"));
   });
}
