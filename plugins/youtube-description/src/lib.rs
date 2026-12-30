use std::collections::HashSet;

use velacord_sdk::{
   Hold,
   Message,
   Tree,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   marks::{
      Drawing,
      Notes,
      Place,
   },
   menus,
   menus::{
      Choice,
      Menu,
      Row,
   },
   past,
   screen,
};

const MUTED: u32 = 0xFF94_9BA4;
const SHOW_FULL: u32 = 0;
const COPY_TEXT: u32 = 1;

velacord_sdk::options! {
   short_length = number(200.0),
      "Characters to show",
      "How much of the description shows before you open the rest from the message menu, from 50 to 2000";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Note,
   Updated,
   Menu,
}

#[derive(Default)]
struct State {
   found:    Notes<String>,
   expanded: HashSet<u64>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn is_youtube(embed: &Tree) -> bool {
   let provider = embed.text("provider/name").unwrap_or_default();
   let url = embed.text("url").unwrap_or_default();
   provider.eq_ignore_ascii_case("youtube")
      || url.contains("youtube.com/")
      || url.contains("youtu.be/")
}

fn description_in(message: &Tree) -> Option<String> {
   message
      .at("embeds")?
      .items()
      .iter()
      .filter(|embed| is_youtube(embed))
      .find_map(|embed| embed.text("description"))
      .map(|text| text.trim().to_owned())
      .filter(|text| !text.is_empty())
}

fn note(id: u64, description: Option<String>) {
   STATE.with_borrow_mut(|state| state.found.set(id, description));
}

fn shortened(text: &str, expanded: bool) -> String {
   if expanded {
      return text.to_owned();
   }
   #[expect(
      clippy::cast_possible_truncation,
      clippy::cast_sign_loss,
      reason = "it stays in a small range"
   )]
   let limit = Options::load().short_length.clamp(50.0, 2000.0) as usize;
   let flat = text
      .lines()
      .map(str::trim)
      .filter(|line| !line.is_empty())
      .collect::<Vec<_>>()
      .join(" · ");
   if flat.chars().count() <= limit {
      return flat;
   }
   let cut = flat.chars().take(limit).collect::<String>();
   format!("{}…", cut.trim_end())
}

struct YoutubeDescription;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Shows the description of YouTube videos under their link preview, with the full text a click away",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for YoutubeDescription {
   async fn start() -> Result<(), String> {
      STATE.with_borrow_mut(|state| state.found.draws_at(Hook::Note, Place::MessageContent, 5))?;
      events::listen(Hook::Updated, Event::MessageUpdate, Only::ALL)
         .needed("no message updates")?;
      menus::add(
         Hook::Menu,
         Menu::Message,
         &Row::new("Video description", "YoutubeNeutral")
            .asking()
            .with(vec![
               Choice::new("Show or shorten the full description"),
               Choice::new("Copy video description"),
            ]),
      )
      .hold()?;
      Ok(())
   }

   async fn heard(_tag: Hook, message: &Heard) {
      if let (Some(id), Some(_)) = (message.id("id"), message.at("embeds")) {
         note(id, description_in(message));
      }
   }

   fn message_fits(_tag: Hook, message: &Message) -> bool {
      description_in(message).is_some()
   }

   async fn message_chosen(_tag: Hook, child: Option<u32>, message: &Message) {
      let (Some(id), Some(description)) = (message.id("id"), description_in(message)) else {
         screen::toast("This message has no YouTube description");
         return;
      };
      if child == Some(COPY_TEXT) {
         screen::copy(&description);
         screen::toast("Video description copied");
         return;
      }
      if child.is_some() && child != Some(SHOW_FULL) {
         return;
      }
      let shortened = STATE.with_borrow_mut(|state| {
         let shortened = state.expanded.remove(&id) || !state.expanded.insert(id);
         state.found.set(id, Some(description));
         state.found.redraw(Some(id));
         shortened
      });
      let length = if shortened { "a short" } else { "the full" };
      screen::toast(&format!("Showing {length} description"));
   }

   fn draw(_tag: Hook, id: u64) -> Option<Drawing> {
      let (text, expanded) = STATE.with_borrow_mut(|state| {
         let text = state.found.of(id, Hook::Note)?.clone();
         Some((text, state.expanded.contains(&id)))
      })?;
      Some(Drawing::words(shortened(&text, expanded), MUTED))
   }

   async fn later(_tag: Hook, id: u64) {
      let message = past::message(id).await;
      note(id, message.as_ref().and_then(description_in));
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      STATE.with_borrow(|state| state.found.redraw(None));
   }
}
