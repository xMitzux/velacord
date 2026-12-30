use phoenix_runtime::Look;
use plugin_harness::{
   App,
   with_plugin,
};

fn css(app: &App) -> Option<String> {
   match &app.looks()[..] {
      [] => None,
      [Look::ThemeCss(css)] => Some(css.clone()),
      looks => panic!("only one theme can be on, not {looks:?}"),
   }
}

#[test]
fn puts_a_preset_on_and_takes_it_off() {
   with_plugin(|app| {
      assert_eq!(css(app), None);

      app.set("theme", "Midnight");
      let midnight = css(app).expect("some theme is on");
      assert!(midnight.contains("--"), "{midnight}");

      app.set("theme", "off");
      assert_eq!(css(app), None);
   });
}

#[test]
fn swaps_one_preset_for_another() {
   with_plugin(|app| {
      app.set("theme", "Midnight");
      let midnight = css(app);

      app.set("theme", "Catppuccin Latte");
      let latte = css(app);
      assert!(latte.is_some() && latte != midnight);
   });
}
