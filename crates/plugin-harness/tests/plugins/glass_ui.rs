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
use serde_json::json;

const TWO_COLORS: &str = "ahoIARoWIhQKByNFNTVBRTcKByNGRjdBMDAgQQ==";
const READY_MADE: &str = "aggIARoEEgIICQ==";
const USUAL: &str = "agIIAQ==";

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

fn settings_change(app: &App, settings: &str, is_partial: bool) {
   app.happens((
      "USER_SETTINGS_PROTO_UPDATE",
      json!({ "partial": is_partial, "settings": { "type": 1, "proto": settings } }),
   ));
}

fn pixels(app: &App) -> Vec<u8> {
   let file = picture(app).expect("a picture lies behind the glass");
   std::fs::read(file).expect("the picture is there")
}

#[test]
fn the_discord_theme_lies_behind_the_glass_and_is_followed() {
   with_plugin(|app| {
      settings_change(app, TWO_COLORS, true);
      opens(app);
      app.page().pick("Your Discord theme");
      app.soon("the whole glass", || {
         glass(app).is_some_and(|glass| glass.sight == Sight::Hidden && glass.lens.is_some())
      });
      app.soon("the two colors", || {
         pixels(app)
            .windows(3)
            .any(|color| color == [0x6D, 0x34, 0x00])
      });
      assert!(app.page().texts().contains(&"Darken"));
      let two_colors = pixels(app);

      settings_change(app, READY_MADE, true);
      app.soon("the other theme", || pixels(app) != two_colors);
      let ready_made = pixels(app);
      settings_change(app, "WgA=", true);
      settings_change(app, "***", false);
      app.wait(Duration::from_secs(1));
      assert_eq!(pixels(app), ready_made);

      restart_once_kept(app);
      assert_eq!(pixels(app), ready_made);

      settings_change(app, USUAL, true);
      app.soon("Discord's usual color", || pixels(app) != ready_made);
      opens(app);
      app.page().pick("See Through");
      app.soon("the desktop again", || picture(app).is_none());
      assert!(app.requests().is_empty());
   });
}

#[test]
fn the_discord_theme_of_your_own_account_is_known_from_the_start() {
   with_plugin(|app| {
      let signs_in = |account: u64, settings: &str| {
         app.happens((
            "READY",
            json!({
               "session_id": "session",
               "user": { "id": account.to_string() },
               "user_settings_proto": settings,
            }),
         ));
      };
      signs_in(app.me(), TWO_COLORS);
      opens(app);
      app.page().pick("Your Discord theme");
      app.soon("the theme", || picture(app).is_some());
      let two_colors = pixels(app);

      signs_in(app.me() + 1, READY_MADE);
      app.wait(Duration::from_secs(1));
      assert_eq!(pixels(app), two_colors);
      signs_in(app.me(), READY_MADE);
      app.soon("the new theme", || pixels(app) != two_colors);
   });
}

#[test]
fn a_theme_discord_has_only_saved_is_known_after_a_start() {
   with_plugin(|app| {
      opens(app);
      app.page().pick("Your Discord theme");
      app.soon("the usual color", || picture(app).is_some());
      let usual = pixels(app);

      app.world().save_settings(TWO_COLORS);
      restart_once_kept(app);
      app.soon("the saved theme", || pixels(app) != usual);
      let two_colors = pixels(app);

      app.happens((
         "READY",
         json!({ "session_id": "session", "user": { "id": app.me().to_string() } }),
      ));
      app.wait(Duration::from_secs(1));
      assert_eq!(pixels(app), two_colors);
      settings_change(app, READY_MADE, true);
      app.soon("the picked theme", || pixels(app) != two_colors);
      assert!(app.requests().is_empty());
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
