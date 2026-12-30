use phoenix_runtime::ButtonSpot;
use plugin_harness::{
   App,
   with_plugin,
};

const GIF: &str = "https://tenor.com/view/cat-1";
const SEND: &str = "POST /channels/*/messages";

fn shuffle(app: &App) -> (Vec<String>, Vec<String>) {
   app.button(ButtonSpot::GifPicker).press();
   (app.requests(), app.toasts())
}

fn shuffle_one_into_a_dm(app: &App, status: u16) -> Vec<String> {
   app.world().add_favorite_gif(GIF);
   let dm = app.world().open_dm();
   app.returns(SEND, status);
   let (requests, toasts) = shuffle(app);
   assert_eq!(requests, [format!(
      r#"POST /channels/{dm}/messages {{"content":"{GIF}"}}"#
   )]);
   toasts
}

#[test]
fn sends_the_only_favorite() {
   with_plugin(|app| assert!(shuffle_one_into_a_dm(app, 200).is_empty()));
}

#[test]
fn says_when_there_are_no_favorites() {
   with_plugin(|app| {
      app.world().open_dm();
      assert_eq!(
         shuffle(app),
         (vec![], vec![
            "There are no favorite GIFs here so far".to_owned()
         ])
      );
   });
}

#[test]
fn asks_for_a_channel_first() {
   with_plugin(|app| {
      app.world().add_favorite_gif(GIF);
      assert_eq!(
         shuffle(app),
         (vec![], vec![
            "Go to a channel before you do this".to_owned()
         ])
      );
   });
}

#[test]
fn says_when_discord_refuses() {
   with_plugin(|app| {
      let refused = "Discord didn't send the GIF. You may not be allowed to post here";
      assert_eq!(shuffle_one_into_a_dm(app, 403), [refused]);
   });
}
