use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   discord::{
      FavoriteGif,
      FavoritesError,
      favorite_gifs,
   },
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   log::{
      Level,
      write,
   },
   system::random_bytes,
   types::{
      Icon,
      Place,
   },
   ui::{
      Button,
      ButtonStyle,
      Component,
      Mounted,
      Node,
      mount,
      toast,
   },
};
use velacord_sdk::Slot;

const SHUFFLE: u32 = 1;
const ARROWS: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="3,18 7,18 16,6 21,6"/><polyline points="3,6 7,6 9.5,9.4"/><polyline points="13.5,14.7 16,18 21,18"/><polyline points="18.5,3.5 21,6 18.5,8.5"/><polyline points="18.5,15.5 21,18 18.5,20.5"/></svg>"##;

struct Shown {
   _mounted: Mounted,
   _button:  Node,
}

thread_local! {
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

fn pick(mut gifs: Vec<FavoriteGif>) -> Option<FavoriteGif> {
   if gifs.is_empty() {
      return None;
   }
   let dice = random_bytes(8)
      .into_iter()
      .fold(0_usize, |number, byte| number.wrapping_mul(256).wrapping_add(usize::from(byte)));
   Some(gifs.swap_remove(dice % gifs.len()))
}

async fn load_favorites() -> Result<Vec<FavoriteGif>, &'static str> {
   favorite_gifs().await.map_err(|err| {
      write(Level::Warn, &format!("gif-shuffle: the favorites did not load: {}", err.name()));
      match err {
         FavoritesError::NoSessionYet => "Discord is still starting. Try again in a moment",
         FavoritesError::Network => "Couldn't load your favorite GIFs. Try again later",
         FavoritesError::Unreadable => "Couldn't read your favorite GIFs",
      }
   })
}

async fn post(channel: u64, link: &str) -> Result<(), &'static str> {
   let request = Write {
      method: WriteMethod::Post,
      path:   format!("/channels/{channel}/messages"),
      body:   Some(format!("{{\"content\":{}}}", link.to_json())),
   };
   match send(request).await {
      Ok(response) if (200..300).contains(&response.status) => Ok(()),
      Ok(response) => {
         write(Level::Warn, &format!("gif-shuffle: sending answered {}", response.status));
         Err(match response.status {
            429 => "That was too fast for Discord. Wait a moment and try again",
            400..=499 => "Discord didn't send the GIF. You may not be allowed to post here",
            _ => "Discord didn't send the GIF. Try again later",
         })
      },
      Err(err) => {
         write(Level::Warn, &format!("gif-shuffle: sending failed: {}", err.name()));
         Err("Couldn't reach Discord. Try again later")
      },
   }
}

async fn send_random(channel: Option<u64>) -> Result<(), &'static str> {
   let channel = channel.ok_or("Open a channel first")?;
   let gif = pick(load_favorites().await?).ok_or("No favorite GIFs yet")?;
   post(channel, &gif.url).await
}

struct GifShuffle;

#[velacord_sdk::plugin(
   grants: [discord_write],
   description: "Sends one of your favorite GIFs at random when you click a button in the GIF picker",
   version: "0.1.2",
   author: "Velacord",
   enabled: false,
   min_velacord: "2026.12.11.0121",
)]
impl Plugin for GifShuffle {
   async fn init() -> Result<(), String> {
      let button = Node::create(SHUFFLE, &Component::Button(Button {
         label:    "Send a random favorite GIF".to_owned(),
         icon:     Some(Icon::Svg(ARROWS.to_owned())),
         style:    ButtonStyle::Icon,
         active:   false,
         disabled: false,
      }))?;
      let mounted = mount(Slot::GifPicker.name(), &button)?;
      SHOWN.set(Some(Shown {
         _mounted: mounted,
         _button:  button,
      }));
      Ok(())
   }

   async fn ui_event(tag: u32, event: Event, place: Place) {
      if tag != SHUFFLE || !matches!(event, Event::Press) {
         return;
      }
      if let Err(explanation) = send_random(place.channel).await {
         toast(explanation);
      }
   }
}
