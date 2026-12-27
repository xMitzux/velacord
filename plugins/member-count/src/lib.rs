use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord::plugin::{
   discord::get,
   host::{
      current_user,
      defer,
      now,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   ui::{
      Decorator,
      Glyph,
      GlyphArt,
      Piece,
      Rendered,
      decorate,
   },
};
use velacord_sdk::Decoration;

const SERVERS: &str = "/users/@me/guilds?with_counts=true&limit=200";
const MYSELF: &str = "/users/@me";
const KEEP_MS: u32 = 5 * 60 * 1000;
const TRY_AGAIN_MS: u32 = 30 * 1000;

const GREEN: u32 = 0xFF23_A55A;
const GREY: u32 = 0xFF94_9BA4;
const DOT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="7" fill="#fff"/></svg>"##;
const RING: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="5.5" fill="none" stroke="#fff" stroke-width="3.5"/></svg>"##;

const COMMA: char = ',';
const DOTTED_LANGUAGES: [&str; 11] = ["da", "de", "el", "es", "hr", "id", "it", "nl", "ro", "tr", "vi"];
const SPACED_LANGUAGES: [&str; 11] = ["bg", "cs", "fi", "fr", "hu", "lt", "no", "pl", "ru", "sv", "uk"];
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
   tooltips:  Option<Decorator>,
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
      self.load_from = now() + u64::from(wait);
      defer(Hook::Outdated.into(), wait.into());
   }

   fn redraw(&self) {
      if let Some(tooltips) = &self.tooltips {
         tooltips.invalidate(None);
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

async fn read(path: &str) -> Result<Value, String> {
   let response = get(path.to_owned()).await?;
   if response.status != 200 {
      return Err(format!("Discord answered with status {}", response.status));
   }
   Value::parse(&response.body).ok_or_else(|| "Discord's answer can't be read".to_owned())
}

fn populations(answer: &Value) -> HashMap<u64, Population> {
   let count = |server: &Value, key: &str| {
      server
         .get(key)
         .and_then(|value| value.unsigned())
         .unwrap_or(0)
   };
   answer
      .items()
      .iter()
      .filter_map(|server| {
         let id = server.get("id")?.unsigned()?;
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
            .get("locale")
            .and_then(|locale| locale.text())
            .map_or(COMMA, |locale| separator_for(&locale));
         STATE.with_borrow_mut(|state| state.separator = Some(separator));
      },
      Err(err) => {
         write(
            Level::Info,
            &format!("the language of the account is unknown, numbers get commas: {err}"),
         );
      },
   }
}

async fn load() {
   let account = current_user();
   learn_separator().await;
   let answer = read(SERVERS).await;
   if current_user() != account {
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
            write(Level::Warn, &format!("the member counts didn't load: {err}"));
         },
      }
   });
}

fn icon(svg: &str, color: u32, fallback: &str) -> Piece {
   Piece {
      text:  fallback.to_owned(),
      color: Some(color),
      icons: vec![Glyph {
         art:   GlyphArt::Svg(svg.to_owned()),
         color: Some(color),
         uri:   None,
      }],
   }
}

fn number(count: u64, separator: char) -> Piece {
   Piece {
      text:  grouped(count, separator),
      color: Some(GREY),
      icons: Vec::new(),
   }
}

struct MemberCount;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [discord_read],
   description: "Hover over a server in the server list to see how many people are online and how many members it has",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
   tags: Hook,
)]
impl Plugin for MemberCount {
   async fn init() -> Result<(), String> {
      let tooltips = decorate(Hook::Tooltip.into(), Decoration::ServerTooltip.name(), 0)?;
      STATE.with_borrow_mut(|state| state.tooltips = Some(tooltips));
      Ok(())
   }

   fn render(_tag: Hook, server: u64) -> Option<Rendered> {
      STATE.with_borrow_mut(|state| {
         if !state.loading && now() >= state.load_from {
            state.loading = true;
            defer(Hook::Load.into(), 0);
         }
         let population = state.servers.get(&server)?;
         let separator = state.separator.unwrap_or(COMMA);
         Some(Rendered {
            pieces: vec![
               icon(DOT, GREEN, ""),
               number(population.online, separator),
               icon(RING, GREY, "  "),
               number(population.members, separator),
            ],
            tint:   None,
         })
      })
   }

   async fn deferred(tag: Hook, wait: u64) {
      match tag {
         Hook::Tooltip => {},
         Hook::Load => load().await,
         Hook::Outdated => {
            sleep(u32::try_from(wait).unwrap_or(KEEP_MS)).await;
            STATE.with_borrow(State::redraw);
         },
      }
   }

   async fn account_switched(_user: u64) {
      STATE.with_borrow_mut(|state| {
         let tooltips = state.tooltips.take();
         *state = State::empty();
         state.tooltips = tooltips;
         state.redraw();
      });
   }
}
