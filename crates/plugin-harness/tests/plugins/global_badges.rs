use plugin_harness::{
   App,
   with_plugin,
};
use serde_json::{
   Value,
   json,
};

const COMMUNITY: &str = "https://badges.equicord.org/users";
const TEAM: &str = "https://velacord.dev/badges.json";

fn contributor(picture: &str) -> Value {
   json!({ "mod": "vencord", "badge": picture, "tooltip": "Contributor" })
}

fn known_contributor() -> Value {
   contributor("https://badges.vencord.dev/contributor.png")
}

fn community_badge(app: &App, person: u64, badge: &Value) {
   app.answers(
      COMMUNITY,
      json!({ "users": { person.to_string(): [badge] } }),
   );
}

fn owner_badge(app: &App, person: u64, version: u32) {
   let owner = json!({
      "label": "Velacord Owner",
      "description": "Created and runs Velacord.",
      "icon": "https://velacord.dev/badges/owner.png",
   });
   app.answers(
      TEAM,
      json!({
         "version": version,
         "badges": { "owner": owner },
         "users": { person.to_string(): ["owner"] },
      }),
   );
}

fn someone_wearing(app: &App, badge: &Value) -> u64 {
   let person = app.world().add_person();
   community_badge(app, person, badge);
   app.restart();
   person
}

fn on_profile(app: &App, person: u64) -> Vec<String> {
   let nitro = json!({ "badges": [{ "description": "Nitro" }] });
   let shown = app.loads(&format!("/users/{person}/profile"), nitro);
   let badges = shown.each("/badges", "description").into_iter();
   badges
      .filter_map(Value::as_str)
      .map(str::to_owned)
      .collect()
}

fn in_directory(app: &App, person: u64) -> Vec<[String; 2]> {
   let shown = app.loads(&format!("/users/{person}/badges"), json!({ "badges": [] }));
   let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
   let names = shown.each("/badges", "name").into_iter().map(text);
   let descriptions = shown.each("/badges", "description").into_iter().map(text);
   names.zip(descriptions).map(<[String; 2]>::from).collect()
}

#[test]
fn puts_a_mods_badge_ahead_of_discords_on_a_profile() {
   with_plugin(|app| {
      let person = someone_wearing(app, &known_contributor());
      let other = app.world().add_person();
      assert_eq!(on_profile(app, person), ["Contributor", "Nitro"]);
      assert_eq!(on_profile(app, other), ["Nitro"]);
   });
}

#[test]
fn leaves_out_art_from_a_host_it_does_not_know() {
   with_plugin(|app| {
      let strange = contributor("https://example.com/contributor.png");
      let person = someone_wearing(app, &strange);
      assert_eq!(on_profile(app, person), ["Nitro"]);
   });
}

#[test]
fn shows_badgevault_badges_once_switched_on() {
   with_plugin(|app| {
      let picture = "https://cdn.discordapp.com/emojis/1.webp";
      let mine = json!({ "mod": "badgevault", "badge": picture, "tooltip": "Mine" });
      let person = someone_wearing(app, &mine);
      assert_eq!(on_profile(app, person), ["Nitro"]);

      app.set("badgeVault", true);
      assert_eq!(on_profile(app, person), ["Mine", "Nitro"]);
   });
}

#[test]
fn names_the_mod_in_the_badge_directory() {
   with_plugin(|app| {
      let person = someone_wearing(app, &known_contributor());
      assert_eq!(in_directory(app, person), [[
         "Contributor",
         "Community badge."
      ]]);

      app.set("showCustom", false);
      assert_eq!(in_directory(app, person), [["Contributor", ""]]);
   });
}

#[test]
fn puts_velacord_team_badges_before_every_other_badge() {
   with_plugin(|app| {
      let person = app.world().add_person();
      let other = app.world().add_person();
      community_badge(app, person, &known_contributor());
      owner_badge(app, person, 1);
      app.restart();
      assert_eq!(on_profile(app, person), [
         "Velacord Owner",
         "Contributor",
         "Nitro"
      ]);
      assert_eq!(on_profile(app, other), ["Nitro"]);
   });
}

#[test]
fn describes_a_velacord_badge_in_the_badge_directory() {
   with_plugin(|app| {
      let person = app.world().add_person();
      owner_badge(app, person, 1);
      app.restart();
      assert_eq!(in_directory(app, person), [[
         "Velacord Owner",
         "Created and runs Velacord."
      ]]);
   });
}

#[test]
fn skips_a_badge_list_from_a_newer_format() {
   with_plugin(|app| {
      let person = app.world().add_person();
      owner_badge(app, person, 2);
      app.restart();
      assert_eq!(on_profile(app, person), ["Nitro"]);
   });
}
