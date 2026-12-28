use phoenix_runtime::Look;
use plugin_harness::{
   App,
   with_plugin,
};

fn fonts(app: &App) -> [String; 2] {
   match app.looks().pop() {
      Some(Look::Fonts { main, mono }) if app.looks().len() == 1 => [main, mono],
      _ => panic!("one pair of fonts is on, not {:?}", app.looks()),
   }
}

#[test]
fn sets_the_one_font_a_search_matches() {
   with_plugin(|app| {
      app.set("mono", "jetbrains");
      assert_eq!(fonts(app), ["", "JetBrains Mono"]);
   });
}

#[test]
fn asks_which_font_when_a_search_matches_two() {
   with_plugin(|app| {
      app.will_pick(1);
      app.set("main", "int");
      assert_eq!(fonts(app)[0], "Inter Display");
   });
}

#[test]
fn keeps_the_fonts_when_nothing_matches() {
   with_plugin(|app| {
      for search in ["inter display", "comic sans"] {
         app.set("main", search);
         assert_eq!(fonts(app)[0], "Inter Display");
      }
   });
}
