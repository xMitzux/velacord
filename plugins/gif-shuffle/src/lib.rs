use velacord_sdk::{
   Spot,
   ToJson as _,
   Trouble,
   app,
   chance::Dice,
   rest,
   rest::{
      Method,
      SavedGif,
   },
   screen,
   screen::{
      Fixed,
      Fixture,
      Slot,
   },
   view::{
      Button,
      ButtonLook,
      Touch,
   },
};

const SHUFFLE: u32 = 1;
const ARROWS: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="3,18 7,18 16,6 21,6"/><polyline points="3,6 7,6 9.5,9.4"/><polyline points="13.5,14.7 16,18 21,18"/><polyline points="18.5,3.5 21,6 18.5,8.5"/><polyline points="18.5,15.5 21,18 18.5,20.5"/></svg>"##;

velacord_sdk::memory! {
   static BUTTON: Fixture = Fixture::new(Slot::GifPicker, SHUFFLE);
}

fn pick(mut gifs: Vec<SavedGif>) -> Option<SavedGif> {
   let drawn = Dice::default().place_in(&gifs);
   (drawn < gifs.len()).then(|| gifs.swap_remove(drawn))
}

async fn load_favorites() -> Result<Vec<SavedGif>, &'static str> {
   rest::saved_gifs().await.map_err(|err| {
      app::warn(&format!(
         "gif-shuffle: the favorites did not load: {}",
         err.name()
      ));
      match err {
         Trouble::NotReady => "Discord is still starting. Try again in a moment",
         Trouble::Offline => "Couldn't load your favorite GIFs. Try again later",
         _ => "Your favorite GIFs can't be read",
      }
   })
}

async fn post(channel: u64, link: &str) -> Result<(), &'static str> {
   match rest::send(
      Method::Post,
      format!("/channels/{channel}/messages"),
      Some(format!("{{\"content\":{}}}", link.to_json())),
   )
   .await
   {
      Ok(response) if (200..300).contains(&response.status) => Ok(()),
      Ok(response) => {
         app::warn(&format!(
            "gif-shuffle: sending answered {}",
            response.status
         ));
         Err(match response.status {
            429 => "That was too fast for Discord. Wait a moment and try again",
            400..=499 => "Discord didn't send the GIF. You may not be allowed to post here",
            _ => "Discord didn't send the GIF. Try again later",
         })
      },
      Err(err) => {
         app::warn(&format!("gif-shuffle: sending failed: {}", err.name()));
         Err("Couldn't reach Discord. Try again later")
      },
   }
}

async fn send_random(channel: Option<u64>) -> Result<(), &'static str> {
   let channel = channel.ok_or("Go to a channel before you do this")?;
   let gif = pick(load_favorites().await?).ok_or("There are no favorite GIFs here so far")?;
   post(channel, &gif.url).await
}

struct GifShuffle;

#[velacord_sdk::plugin(
   description: "Sends one of your favorite GIFs at random when you click a button in the GIF picker",
   version: "0.1.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for GifShuffle {
   async fn start() -> Result<(), String> {
      BUTTON.show(true, || {
         Button::new(
            "Sends one of your favorite GIFs at random",
            ButtonLook::Symbol,
         )
         .drawn(ARROWS)
         .into()
      });
      Ok(())
   }

   async fn touched(tag: u32, event: Touch, place: Spot) {
      if tag != SHUFFLE || !matches!(event, Touch::Pressed) {
         return;
      }
      if let Err(explanation) = send_random(place.channel).await {
         screen::toast(explanation);
      }
   }
}
