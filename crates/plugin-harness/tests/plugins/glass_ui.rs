use std::{
   path::PathBuf,
   time::Duration,
};

use phoenix_runtime::{
   ButtonSpot,
   CommandEnd,
   Glass,
   Look,
   Sight,
};
use plugin_harness::{
   App,
   with_plugin,
};

fn glass(app: &App) -> Option<Glass> {
   app.looks().into_iter().find_map(|look| {
      match look {
         Look::Glass(glass) => Some(glass),
         _ => None,
      }
   })
}

fn css(app: &App) -> String {
   app.looks()
      .into_iter()
      .find_map(|look| {
         match look {
            Look::ThemeCss(css) => Some(css),
            _ => None,
         }
      })
      .expect("glass has colors of its own")
}

fn picture(app: &App) -> Option<PathBuf> {
   glass(app)?.lens?.picture
}

fn opens(app: &App) {
   assert!(matches!(app.command("glass", ""), CommandEnd::Nothing));
   assert_eq!(app.page().title(), "Glass UI");
}

fn restart_once_kept(app: &App) {
   app.wait(Duration::from_secs(1));
   app.restart();
}

#[test]
fn starts_with_the_desktop_behind_it() {
   with_plugin(|app| {
      let glass = glass(app).expect("glass is on");
      assert_ne!(glass.sight, Sight::Hidden);
      assert!(glass.lens.is_some());
      assert_eq!(picture(app), None);
      assert_eq!(app.looks().len(), 3);
   });
}

#[test]
fn a_look_changes_everything_and_undo_brings_it_back() {
   with_plugin(|app| {
      let before = (glass(app), css(app));
      app.button(ButtonSpot::AccountActions).press();
      assert_eq!(app.page().title(), "Glass UI");
      app.page().pick("Frosted");
      app.soon("the other look", || glass(app) != before.0);
      assert_eq!(glass(app).expect("glass is on").sight, Sight::Hidden);
      assert!(picture(app).is_some_and(|file| file.exists()));

      app.page().press("Undo");
      app.soon("the first look", || (glass(app), css(app)) == before);
   });
}

#[test]
fn a_slider_works_at_once_and_stays_after_a_restart() {
   with_plugin(|app| {
      opens(app);
      let before = glass(app);
      app.page().slide("Thin line around the glass", 90.0);
      app.soon("the thicker line", || glass(app) != before);
      let after = glass(app);
      restart_once_kept(app);
      assert_eq!(glass(app), after);
      opens(app);
      assert!((app.page().slid("Thin line around the glass") - 90.0).abs() < 0.5);
   });
}

#[test]
fn only_sliders_that_do_something_are_shown() {
   const NEED_A_PICTURE: [&str; 5] = [
      "Blur",
      "Darken",
      "Color strength",
      "Blur behind the glass",
      "Bend at the edges",
   ];
   with_plugin(|app| {
      let shown = || {
         let page = app.page();
         let texts = page.texts();
         NEED_A_PICTURE.map(|label| texts.contains(&label))
      };
      opens(app);
      assert_eq!(shown(), [false; 5]);
      app.page().pick("Liquid Glass");
      app.soon("the other sliders", || shown() == [true; 5]);
      app.page().pick("See Through");
      app.soon("the short window", || shown() == [false; 5]);
   });
}

#[test]
fn off_is_off_until_it_is_turned_on_again() {
   with_plugin(|app| {
      app.press_option("open");
      app.page().press("Turn Glass Off");
      app.soon("the usual Discord", || app.looks().is_empty());
      restart_once_kept(app);
      assert!(app.looks().is_empty());

      app.button(ButtonSpot::AccountActions).press();
      app.page().press("Turn Glass On");
      app.soon("glass again", || glass(app).is_some());
   });
}

#[test]
fn the_button_can_go_and_the_command_stays() {
   with_plugin(|app| {
      app.set("panelButton", false);
      opens(app);
   });
}
