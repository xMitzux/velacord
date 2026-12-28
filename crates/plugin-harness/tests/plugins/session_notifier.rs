use plugin_harness::{
   App,
   with_plugin,
};

const TITLE: &str = "A new device signed in to your account";
const ADVICE: &str =
   ". If this wasn't you, log it out in Settings, Devices and change your password.";

fn announced_after_a_restart(app: &App) -> Vec<String> {
   app.restart();
   let banners = app.banners();
   assert!(
      banners.iter().all(|banner| banner.title == TITLE),
      "{banners:?}"
   );
   banners
      .iter()
      .map(|banner| banner.body.trim_end_matches(ADVICE).to_owned())
      .collect()
}

#[test]
fn announces_a_device_that_signs_in_once() {
   with_plugin(|app| {
      assert!(announced_after_a_restart(app).is_empty());

      app.world()
         .add_device("Windows", "Discord Client", "Berlin, Germany");
      for _ in 0..2 {
         let announced = announced_after_a_restart(app);
         assert_eq!(announced, ["Windows · Discord Client · Berlin, Germany"]);
      }
   });
}

#[test]
fn names_a_device_discord_knows_nothing_of() {
   with_plugin(|app| {
      app.world().add_device("", "", "");
      assert_eq!(announced_after_a_restart(app), ["Unknown device"]);
   });
}
