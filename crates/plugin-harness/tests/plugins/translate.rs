use log::{
   Level,
   Log,
   Metadata,
   Record,
};
use phoenix_runtime::{
   Decoration,
   console::{
      self,
      Tee,
   },
};
use plugin_harness::{
   App,
   Message,
   scenario,
};
use serde::Serialize;

const TRANSLATE: &str = "https://translate-pa.googleapis.com/v1/translate";
const LANGUAGES: &str = "https://translate-pa.googleapis.com/v1/supportedLanguages";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Translated {
   translation:     &'static str,
   source_language: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Languages {
   source_languages: [Language; 2],
}

#[derive(Serialize)]
struct Language {
   language: &'static str,
   name:     &'static str,
}

fn google(app: &App, translation: &'static str, source_language: &'static str) {
   app.web(TRANSLATE, 200, &Translated {
      translation,
      source_language,
   });
   app.web(LANGUAGES, 200, &Languages {
      source_languages: [
         Language {
            language: "es",
            name:     "Spanish",
         },
         Language {
            language: "en",
            name:     "English",
         },
      ],
   });
}

fn under(app: &App, message: u64) -> Vec<String> {
   app.decorations(Decoration::MessageContent, message)
      .iter()
      .map(|drawn| drawn.text())
      .collect()
}

scenario!(shows_only_on_a_message_with_text, |app| {
   let row = app.action();
   assert!(row.shown_on(&Message::new(900).saying("hola")));
   assert!(!row.shown_on(&Message::new(901)));
});

scenario!(draws_the_translation_under_the_message, |app| {
   google(app, "hello", "es");

   app.action().press(&Message::new(900).saying("hola"));

   assert_eq!(under(app, 900), ["hello (Spanish)"]);
});

scenario!(says_when_the_message_is_in_the_target_language, |app| {
   google(app, "hello", "en");

   app.action().press(&Message::new(900).saying("hello"));

   assert_eq!(under(app, 900), ["Already in English"]);
});

scenario!(says_when_google_fails, |app| {
   app.web(TRANSLATE, 500, &());

   app.action().press(&Message::new(900).saying("hola"));

   assert_eq!(under(app, 900), [
      "Couldn't translate this message right now. Try again later."
   ]);
});

struct Quiet;

impl Log for Quiet {
   fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
      true
   }

   fn flush(&self) {}

   fn log(&self, _record: &Record<'_>) {}
}

scenario!(a_token_never_reaches_the_log, |app| {
   let written = |text: &str| {
      let mut record = Record::builder();
      let record = record.level(Level::Info);
      Tee(Quiet).log(&record.args(format_args!("asked with {text}")).build());
      console::lines()[0].text.clone()
   };
   app.setting("kagiToken").text("abc123/xyz");
   assert_eq!(written("abc123/xyz"), "asked with [redacted]");
   assert_eq!(written("abc123%2Fxyz"), "asked with [redacted]");
   app.setting("kagiToken").text("");
   assert_eq!(written("abc123/xyz"), "asked with abc123/xyz");
});
