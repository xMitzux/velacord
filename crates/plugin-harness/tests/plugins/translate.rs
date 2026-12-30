use log::{
   Level,
   Log,
   Metadata,
   Record,
};
use phoenix_runtime::{
   Decoration,
   WhereInMenu,
   console::{
      self,
      Twofold,
   },
};
use plugin_harness::{
   App,
   Message,
   with_plugin,
};
use serde_json::json;

const TRANSLATE: &str = "https://translate-pa.googleapis.com/v1/translate";
const LANGUAGES: &str = "https://translate-pa.googleapis.com/v1/supportedLanguages";

fn google_reads(app: &App, language: &str) {
   app.answers(
      TRANSLATE,
      json!({ "translation": "hello", "sourceLanguage": language }),
   );
   app.answers(
      LANGUAGES,
      json!({ "sourceLanguages": [
      { "language": "es", "name": "Spanish" },
      { "language": "en", "name": "English" },
   ] }),
   );
}

fn translate(app: &App, text: &str) -> Vec<String> {
   app.row(WhereInMenu::Message)
      .press(&Message::new(900).text(text));
   app.drawn(Decoration::MessageContent, 900)
}

#[test]
fn shows_only_on_a_message_with_text() {
   with_plugin(|app| {
      let row = app.row(WhereInMenu::Message);
      assert!(row.shows_on(&Message::new(900).text("hola")));
      assert!(!row.shows_on(&Message::new(901)));
   });
}

#[test]
fn draws_the_translation_under_the_message() {
   with_plugin(|app| {
      google_reads(app, "es");
      assert_eq!(translate(app, "hola"), ["hello (Spanish)"]);
   });
}

#[test]
fn says_when_the_message_is_in_the_target_language() {
   with_plugin(|app| {
      google_reads(app, "en");
      assert_eq!(translate(app, "hello"), ["This is English already"]);
   });
}

#[test]
fn says_when_google_fails() {
   with_plugin(|app| {
      app.returns(TRANSLATE, 500);
      let failed = "Couldn't translate this message right now. Try again later.";
      assert_eq!(translate(app, "hola"), [failed]);
   });
}

struct Quiet;

impl Log for Quiet {
   fn enabled(&self, _: &Metadata<'_>) -> bool {
      true
   }

   fn log(&self, _: &Record<'_>) {}

   fn flush(&self) {}
}

fn logged(token: &str) -> String {
   let mut record = Record::builder();
   record.level(Level::Info);
   Twofold(Quiet).log(&record.args(format_args!("asked with {token}")).build());
   console::lines()[0].text.clone()
}

#[test]
fn a_token_never_reaches_the_log() {
   with_plugin(|app| {
      app.set("kagiToken", "abc123/xyz");
      for written in ["abc123/xyz", "abc123%2Fxyz"] {
         assert_eq!(logged(written), "asked with [redacted]");
      }

      app.set("kagiToken", "");
      assert_eq!(logged("abc123/xyz"), "asked with abc123/xyz");
   });
}
