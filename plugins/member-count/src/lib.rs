use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord_sdk::{
   Tree,
   app,
   marks::{
      self,
      Art,
      Drawing,
      Marker,
      Piece,
      Place,
      Symbol,
   },
   rest,
};

const SERVERS: &str = "/users/@me/guilds?with_counts=true&limit=200";
const MYSELF: &str = "/users/@me";
const KEEP_MS: u32 = 5 * 60 * 1000;
const TRY_AGAIN_MS: u32 = 30 * 1000;

const GREEN: u32 = 0xFF23_A55A;
const GREY: u32 = 0xFF94_9BA4;
const DOT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="7" fill="#fff"/></svg>"##;
const RING: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="5.5" fill="none" stroke="#fff" stroke-width="3.5"/></svg>"##;

const COMMA: char = ',';
const DOTTED_LANGUAGES: [&str; 11] = [
   "da", "de", "el", "es", "hr", "id", "it", "nl", "ro", "tr", "vi",
];
const SPACED_LANGUAGES: [&str; 11] = [
   "bg", "cs", "fi", "fr", "hu", "lt", "no", "pl", "ru", "sv", "uk",
];
const NARROW_SPACE: char = '\u{202f}';

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Tooltip,
   Load,
   Outdated,
}

#[derive(Clone, Copy)]
struct Population {
   online:  u64,
   members: u64,
}

struct State {
   servers:   HashMap<u64, Population>,
   load_from: u64,
   loading:   bool,
   separator: Option<char>,
   tooltips:  Option<Marker>,
}

impl State {
   fn empty() -> Self {
      Self {
         servers:   HashMap::new(),
         load_from: 0,
         loading:   false,
         separator: None,
         tooltips:  None,
      }
   }

   fn load_after(&mut self, wait: u32) {
      self.loading = false;
      self.load_from = app::clock() + u64::from(wait);
      app::later(Hook::Outdated, wait.into());
   }

   fn redraw(&self) {
      if let Some(tooltips) = &self.tooltips {
         tooltips.refresh(None);
      }
   }
}

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State::empty());
}

fn separator_for(locale: &str) -> char {
   let language = locale.split('-').next().unwrap_or(locale);
   if locale == "pt-BR" || (DOTTED_LANGUAGES.contains(&language) && locale != "es-419") {
      '.'
   } else if SPACED_LANGUAGES.contains(&language) {
      NARROW_SPACE
   } else {
      COMMA
   }
}

fn grouped(number: u64, separator: char) -> String {
   let digits = number.to_string();
   let mut text = String::with_capacity(digits.len() + digits.len() / 3);
   for (index, digit) in digits.chars().enumerate() {
      if index > 0 && (digits.len() - index).is_multiple_of(3) {
         text.push(separator);
      }
      text.push(digit);
   }
   text
}

async fn read(path: &str) -> Result<Tree, String> {
   let response = rest::get(path.to_owned()).await?;
   if response.status != 200 {
      return Err(format!("Discord answered with status {}", response.status));
   }
   response
      .body
      .tree()
      .ok_or_else(|| "Discord's answer can't be read".to_owned())
}

fn populations(answer: &Tree) -> HashMap<u64, Population> {
   let count = |server: &Tree, key: &str| {
      server
         .field(key)
         .and_then(|value| value.as_id())
         .unwrap_or(0)
   };
   answer
      .items()
      .iter()
      .filter_map(|server| {
         let id = server.id("id")?;
         Some((id, Population {
            online:  count(server, "approximate_presence_count"),
            members: count(server, "approximate_member_count"),
         }))
      })
      .collect()
}

async fn learn_separator() {
   if STATE.with_borrow(|state| state.separator.is_some()) {
      return;
   }
   match read(MYSELF).await {
      Ok(myself) => {
         let separator = myself
            .text("locale")
            .map_or(COMMA, |locale| separator_for(&locale));
         STATE.with_borrow_mut(|state| state.separator = Some(separator));
      },
      Err(err) => {
         app::note(&format!(
            "the language of the account is unknown, numbers get commas: {err}"
         ));
      },
   }
}

async fn load() {
   let account = app::me();
   learn_separator().await;
   let answer = read(SERVERS).await;
   if app::me() != account {
      return;
   }
   STATE.with_borrow_mut(|state| {
      match answer {
         Ok(answer) => {
            state.servers = populations(&answer);
            state.load_after(KEEP_MS);
            state.redraw();
         },
         Err(err) => {
            state.load_after(TRY_AGAIN_MS);
            app::warn(&format!("the member counts didn't load: {err}"));
         },
      }
   });
}

fn icon(svg: &str, color: u32, fallback: &str) -> Piece {
   Piece {
      text:    fallback.to_owned(),
      color:   Some(color),
      symbols: vec![Symbol {
         art:   Art::Still(svg.to_owned()),
         color: Some(color),
         link:  None,
      }],
   }
}

fn number(count: u64, separator: char) -> Piece {
   Piece {
      text:    grouped(count, separator),
      color:   Some(GREY),
      symbols: Vec::new(),
   }
}

struct MemberCount;

#[velacord_sdk::plugin(
   platform: "desktop",
   description: "Hover over a server in the server list to see how many people are online and how many members it has",
   version: "1.0.3",
   author: "Velacord",
   enabled: false,
   tags: Hook,
)]
impl Plugin for MemberCount {
   async fn start() -> Result<(), String> {
      let tooltips = marks::add(Hook::Tooltip, Place::ServerTooltip, 0)?;
      STATE.with_borrow_mut(|state| state.tooltips = Some(tooltips));
      Ok(())
   }

   fn draw(_tag: Hook, server: u64) -> Option<Drawing> {
      STATE.with_borrow_mut(|state| {
         if !state.loading && app::clock() >= state.load_from {
            state.loading = true;
            app::later(Hook::Load, 0);
         }
         let population = state.servers.get(&server)?;
         let separator = state.separator.unwrap_or(COMMA);
         Some(Drawing {
            pieces: vec![
               icon(DOT, GREEN, ""),
               number(population.online, separator),
               icon(RING, GREY, "  "),
               number(population.members, separator),
            ],
            wash:   None,
         })
      })
   }

   async fn later(tag: Hook, wait: u64) {
      match tag {
         Hook::Tooltip => {},
         Hook::Load => load().await,
         Hook::Outdated => {
            app::sleep(u32::try_from(wait).unwrap_or(KEEP_MS)).await;
            STATE.with_borrow(State::redraw);
         },
      }
   }

   async fn account(_user: u64) {
      STATE.with_borrow_mut(|state| {
         let tooltips = state.tooltips.take();
         *state = State::empty();
         state.tooltips = tooltips;
         state.redraw();
      });
   }
}
