use phoenix_runtime::WhereInMenu;
use plugin_harness::{
   App,
   Message,
   with_plugin,
};

const TINEYE: u32 = 3;

fn search(app: &App, files: &[&str]) -> Vec<String> {
   let message = files
      .iter()
      .fold(Message::new(900), |message, file| message.file(file));
   app.row(WhereInMenu::Message).press_child(TINEYE, &message);
   app.opened()
}

fn tineye(file: &str) -> String {
   let picture = format!("https%3A%2F%2Fcdn.discordapp.com%2Fattachments%2F900%2F{file}");
   format!("https://www.tineye.com/search?url={picture}")
}

#[test]
fn shows_only_on_a_message_with_an_image() {
   with_plugin(|app| {
      let row = app.row(WhereInMenu::Message);
      let shows = |message: Message| row.shows_on(&message);
      assert!(shows(Message::new(900).file("cat.png")));
      assert!(!shows(Message::new(901).file("notes.txt")) && !shows(Message::new(902)));
   });
}

#[test]
fn opens_the_engine_picked_in_the_submenu() {
   with_plugin(|app| assert_eq!(search(app, &["cat.png"]), [tineye("1%2Fcat.png")]));
}

#[test]
fn asks_which_image_when_there_are_two() {
   with_plugin(|app| {
      app.will_pick(1);
      assert_eq!(search(app, &["cat.png", "dog.jpg"]), [tineye(
         "2%2Fdog.jpg"
      )]);
   });
}

#[test]
fn opens_nothing_when_the_picker_is_dismissed() {
   with_plugin(|app| assert!(search(app, &["cat.png", "dog.jpg"]).is_empty()));
}
