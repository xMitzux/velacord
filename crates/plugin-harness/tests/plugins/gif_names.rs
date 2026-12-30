use phoenix_runtime::{
   CommandEnd,
   WhereInMenu,
};
use plugin_harness::{
   App,
   Message,
   with_plugin,
};

const GIF: &str = "https://cdn.discordapp.com/attachments/900/1/party-time.gif";

fn a_gif() -> Message {
   Message::new(900).file("party-time.gif")
}

fn name_it_jolly(app: &App) {
   app.row(WhereInMenu::Message).press(&a_gif());
   app.page().write("jolly");
   app.page().press("Save");
}

#[test]
fn shows_only_on_a_message_with_a_gif() {
   with_plugin(|app| {
      let row = app.row(WhereInMenu::Message);
      assert!(row.shows_on(&a_gif()));
      assert!(!row.shows_on(&Message::new(901).file("notes.txt")));
   });
}

#[test]
fn sends_a_named_gif_for_its_name_in_colons() {
   with_plugin(|app| {
      name_it_jolly(app);
      assert_eq!(app.send("look :jolly:"), Some(format!("look {GIF}")));
      assert_eq!(app.send("look :other:").as_deref(), Some("look :other:"));
   });
}

#[test]
fn sends_a_named_gif_from_its_command() {
   with_plugin(|app| {
      name_it_jolly(app);
      let outcome = app.command("namedgif", "jolly");
      assert_eq!(outcome, CommandEnd::Send(GIF.to_owned()));
   });
}

#[test]
fn says_when_no_gif_has_the_name() {
   with_plugin(|app| {
      assert_eq!(app.command("namedgif", "jolly"), CommandEnd::Nothing);
      assert_eq!(app.toasts(), [
         "You have no GIF called :jolly:. See yours with /gifs"
      ]);
   });
}
