use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use velacord_sdk::{
   Icon,
   Message,
   Tree,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
      Place,
   },
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   past,
   screen,
};

const KEPT: usize = 2048;
const MUTED: u32 = 0xFF94_9BA4;
const SHOW_FULL: u32 = 0;
const COPY_TEXT: u32 = 1;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "shortLength",
      title = "Characters to show",
      about = "How much of the description shows before you open the rest from the message menu, from 50 to 2000",
      usual = 200.0
   )]
   short_length: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Note,
   Updated,
   Menu,
}

#[derive(Default)]
struct State {
   found:     HashMap<u64, Option<String>>,
   order:     VecDeque<u64>,
   pending:   HashSet<u64>,
   expanded:  HashSet<u64>,
   decorator: Option<Marker>,
   updates:   Option<Listener>,
   action:    Option<Entry>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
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

fn remember(id: u64, description: Option<String>) {
   STATE.with_borrow_mut(|state| {
      state.pending.remove(&id);
      if state.found.insert(id, description).is_none() {
         state.order.push_back(id);
      }
      while state.order.len() > KEPT {
         if let Some(old) = state.order.pop_front() {
            state.found.remove(&old);
            state.expanded.remove(&old);
         }
      }
      if let Some(decorator) = state.decorator.as_ref() {
         decorator.refresh(Some(id));
      }
   });
}

fn shortened(text: &str, expanded: bool) -> String {
   if expanded {
      return text.to_owned();
   }
   #[expect(
      clippy::cast_possible_truncation,
      clippy::cast_sign_loss,
      reason = "clamped to a small range"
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

fn description_of(message: &Message) -> Option<String> {
   description_in(message)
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
      let decorator =
         marks::add(Hook::Note, Place::MessageContent, 5).map_err(|err| err.name().to_owned())?;
      let updates = events::listen(Hook::Updated, Event::MessageUpdate, Only::ALL)
         .map_err(|err| format!("no message updates: {err:?}"))?;
      let action = menus::add(Hook::Menu, Menu::Message, &Row {
         face:       Choice {
            label:  "Video description".to_owned(),
            icon:   Some(Icon::Named("YoutubeNeutral".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   vec![
            Choice {
               label:  "Show or shorten the full description".to_owned(),
               icon:   None,
               danger: false,
            },
            Choice {
               label:  "Copy video description".to_owned(),
               icon:   None,
               danger: false,
            },
         ],
      })
      .map_err(|err| err.name())?;
      STATE.with_borrow_mut(|state| {
         state.decorator = Some(decorator);
         state.updates = Some(updates);
         state.action = Some(action);
      });
      Ok(())
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      let json = payload;
      if json.at("embeds").is_none() {
         return;
      }
      if let Some(id) = payload.id("id") {
         remember(id, description_in(&json));
      }
   }

   fn message_fits(_tag: Hook, message: &Message) -> bool {
      description_of(message).is_some()
   }

   async fn message_chosen(_tag: Hook, child: Option<u32>, message: &Message) {
      let (Some(id), Some(description)) = (message.id("id"), description_of(message)) else {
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
      let now_expanded = STATE.with_borrow_mut(|state| {
         if state.expanded.remove(&id) {
            false
         } else {
            state.expanded.insert(id);
            true
         }
      });
      remember(id, Some(description));
      if now_expanded {
         screen::toast("Showing the full description");
      } else {
         screen::toast("Showing a short description");
      }
   }

   fn draw(_tag: Hook, id: u64) -> Option<Drawing> {
      let known = STATE.with_borrow(|state| state.found.get(&id).cloned());
      let Some(description) = known else {
         if STATE.with_borrow_mut(|state| state.pending.insert(id)) {
            app::later(Hook::Note, id);
         }
         return None;
      };
      let expanded = STATE.with_borrow(|state| state.expanded.contains(&id));
      Some(Drawing {
         pieces: vec![Piece {
            text:    shortened(&description?, expanded),
            color:   Some(MUTED),
            symbols: Vec::new(),
         }],
         wash:   None,
      })
   }

   async fn later(_tag: Hook, id: u64) {
      let description = past::message(id)
         .await
         .and_then(|message| description_of(&message));
      remember(id, description);
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      STATE.with_borrow(|state| {
         if let Some(decorator) = state.decorator.as_ref() {
            decorator.refresh(None);
         }
      });
   }
}
