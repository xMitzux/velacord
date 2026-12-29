use velacord_sdk::{
   ToJson as _,
   build,
};
mod cache;
mod clock;
mod opts;
mod page;
mod voice;

use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::HashSet,
};

use velacord_sdk::{
   Icon,
   Spot,
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   lists::{
      self,
      Label,
      RuleSet,
      Which,
   },
   menus::{
      self,
      Choice,
      Entry,
      On,
      Row,
   },
   options,
   screen,
   store,
   travel,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
};

const HOOK_VOICE: u32 = 1;
const HOOK_CHANNELS: u32 = 2;
const HOOK_MARKS: u32 = 3;
const COMMAND: u32 = 4;
const MENU_ADD: u32 = 5;
const MENU_REMOVE: u32 = 6;
const PAGE_ROOT: u32 = 10;
const OPEN_ROWS: u32 = 1000;
const DROP_ROWS: u32 = 3000;
const FAVORITE_LIMIT: usize = 50;
const KEY: &str = "favorites";
const MARK_DELAY_MS: u32 = 1500;
const GOLD: u32 = 0xFFF0_B232;
const GREEN: u32 = 0x57_F287;
const VIOLET: u32 = 0x7C_5CF6;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Favorite {
   channel: u64,
   guild:   Option<u64>,
   name:    String,
}

#[derive(Default)]
struct State {
   hooks:       Vec<Listener>,
   menus:       Vec<Entry>,
   command:     Option<Command>,
   rules:       Option<RuleSet>,
   favorites:   Vec<Favorite>,
   voice_rooms: HashSet<u64>,
   shown_marks: Vec<(u64, String)>,
   marks_on:    bool,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static MARKING: Flag<bool> = const { Flag::new(false) };
}

fn load_favorites() {
   let saved = store::load::<Vec<Favorite>>(KEY).unwrap_or_default();
   STATE.with_borrow_mut(|state| state.favorites = saved);
}

fn save_favorites() {
   let json = STATE.with_borrow(|state| state.favorites.to_json());
   if let Err(err) = store::write(KEY, &json) {
      app::warn(&format!("saving voice favorites: {}", err.name()));
      screen::toast("Couldn't save your voice favorites");
   }
}

fn is_favorite(channel: u64) -> bool {
   STATE.with_borrow(|state| {
      state
         .favorites
         .iter()
         .any(|favorite| favorite.channel == channel)
   })
}

async fn learn_voice_rooms() {
   let found = cache::rows(
      "SELECT k FROM channels WHERE json_extract(CAST(v AS TEXT), '$.type') IN (2, 13)",
      Vec::new(),
   )
   .await
   .iter()
   .filter_map(|row| {
      cache::cell_text(row.first())?
         .rsplit(':')
         .next()?
         .parse::<u64>()
         .ok()
   })
   .collect::<HashSet<_>>();
   STATE.with_borrow_mut(|state| state.voice_rooms.extend(found));
}

fn learn_channel(payload: &Heard) {
   let json = payload;
   let Some(channel) = cache::id(&json, "id") else {
      return;
   };
   cache::forget_channel(channel);
   let kind = json.whole("type");
   STATE.with_borrow_mut(|state| {
      if payload.name.clone() == "CHANNEL_DELETE" {
         state.voice_rooms.remove(&channel);
      } else if matches!(kind, Some(2 | 13)) {
         state.voice_rooms.insert(channel);
      }
   });
}

fn mark_text(count: usize) -> String {
   if count == 0 {
      "\u{2605}".to_owned()
   } else {
      format!("\u{2605} {count}")
   }
}

fn apply_marks() {
   STATE.with_borrow_mut(|state| {
      let Some(rules) = state.rules.as_ref() else {
         return;
      };
      if !state.marks_on {
         if !state.shown_marks.is_empty() {
            rules.reset();
            state.shown_marks.clear();
         }
         return;
      }
      let wanted = state
         .favorites
         .iter()
         .map(|favorite| {
            (
               favorite.channel,
               mark_text(voice::count_in(favorite.channel)),
            )
         })
         .collect::<Vec<_>>();
      if wanted == state.shown_marks {
         return;
      }
      let marks = wanted
         .iter()
         .map(|(channel, text)| {
            Label {
               about: *channel,
               text:  text.clone(),
               color: Some(GOLD),
            }
         })
         .collect::<Vec<_>>();
      match rules.label(&marks) {
         Ok(()) => state.shown_marks = wanted,
         Err(err) => app::note(&format!("marking voice favorites: {}", err.name())),
      }
   });
}

fn marks_soon() {
   if !MARKING.replace(true) {
      app::later(HOOK_MARKS, 0);
   }
}

async fn add_favorite(channel: u64) {
   if STATE.with_borrow(|state| state.favorites.len()) >= FAVORITE_LIMIT {
      screen::toast("You already have 50 voice favorites. Remove one first");
      return;
   }
   let info = cache::channel_info(channel).await;
   let name = cache::place_label(channel, info.guild).await;
   STATE.with_borrow_mut(|state| {
      if !state
         .favorites
         .iter()
         .any(|favorite| favorite.channel == channel)
      {
         state.favorites.push(Favorite {
            channel,
            guild: info.guild,
            name: name.clone(),
         });
      }
   });
   save_favorites();
   apply_marks();
   screen::toast(&format!("Added {name} to your voice favorites"));
   refresh().await;
}

async fn remove_favorite(channel: u64) {
   let removed = STATE.with_borrow_mut(|state| {
      let at = state
         .favorites
         .iter()
         .position(|favorite| favorite.channel == channel)?;
      Some(state.favorites.remove(at))
   });
   let Some(removed) = removed else {
      return;
   };
   save_favorites();
   apply_marks();
   screen::toast(&format!(
      "Removed {} from your voice favorites",
      removed.name
   ));
   refresh().await;
}

async fn build() -> Option<Node> {
   let column = build::column(0, Gap::Medium)?;
   let favorites = STATE.with_borrow(|state| state.favorites.clone());
   if favorites.is_empty() {
      build::add(
         &column,
         build::text(
            "No voice favorites yet. Right-click a voice channel and pick Add to voice favorites.",
            Lettering::Quiet,
         ),
      );
      return Some(column);
   }
   let mut ordered = favorites.iter().enumerate().collect::<Vec<_>>();
   ordered.sort_by_key(|(_, favorite)| std::cmp::Reverse(voice::count_in(favorite.channel)));
   for (index, favorite) in ordered {
      let inside = voice::in_channel(favorite.channel);
      let card = build::card(
         Some(&favorite.name),
         Some(if inside.is_empty() { VIOLET } else { GREEN }),
      )?;
      if inside.is_empty() {
         build::add(&card, build::text("Empty right now", Lettering::Quiet));
      } else {
         let mut names = Vec::new();
         for (user, state) in inside.iter().take(15) {
            let mut line = cache::user_name(*user).await;
            if state.stream {
               line.push_str(" (live)");
            }
            names.push(line);
         }
         let more = inside.len().saturating_sub(15);
         let mut text = names.join(", ");
         if more > 0 {
            text.push_str(&format!(" and {more} more"));
         }
         build::add(
            &card,
            build::text(
               &format!(
                  "{} inside: {text}",
                  cache::plural(inside.len() as u64, "person", "people")
               ),
               Lettering::Normal,
            ),
         );
         if let Some(first) = inside.first() {
            build::add(
               &card,
               build::text(
                  &format!(
                     "Busy for {}",
                     clock::span(app::clock().saturating_sub(first.1.since))
                  ),
                  Lettering::Quiet,
               ),
            );
         }
      }
      let buttons = build::row(0, Gap::Small)?;
      let index = u32::try_from(index).unwrap_or(0);
      build::add(
         &buttons,
         build::button(OPEN_ROWS + index, "Open", ButtonLook::Second),
      );
      build::add(
         &buttons,
         build::button(DROP_ROWS + index, "Remove", ButtonLook::Bare),
      );
      card.put(&buttons, None);
      column.put(&card, None);
   }
   build::add(
      &column,
      build::text(
         "Who is inside is learned while Discord is open. Opening a channel shows it, it does not join the call.",
         Lettering::Quiet,
      ),
   );
   Some(column)
}

async fn refresh() {
   if page::is_open() {
      page::fill(build().await);
   }
}

async fn open() {
   if page::open("Voice favorites", PAGE_ROOT) {
      refresh().await;
   }
}

fn favorite_at(index: u32) -> Option<Favorite> {
   STATE.with_borrow(|state| state.favorites.get(index as usize).cloned())
}

fn menu_row(label: &str) -> Row {
   Row {
      face:       Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Named("Star".to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: true,
      children:   Vec::new(),
   }
}

struct VoiceFavorites;

#[velacord_sdk::plugin(
   description: "Lets you star voice channels from their menu, marks them in the channel list with how many people are inside and lists them all with /voicefav",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for VoiceFavorites {
   async fn start() -> Result<(), String> {
      options::show(&[
         opts::switch(
            "marks",
            "Star in the channel list",
            "Show a star and the number of people inside next to your favorite voice channels",
            true,
         ),
         opts::button(
            "open",
            "Open voice favorites",
            "Shows your favorite voice channels and who is inside",
         ),
      ]);
      load_favorites();
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for event in voice::EVENTS {
         match events::listen(HOOK_VOICE, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => app::note(&format!("{event} is not followed: {err:?}")),
         }
      }
      for event in ["CHANNEL_CREATE", "CHANNEL_UPDATE", "CHANNEL_DELETE"] {
         if let Ok(hook) = events::listen(HOOK_CHANNELS, event, all) {
            hooks.push(hook);
         }
      }
      let mut menus = Vec::new();
      for (tag, label) in [
         (MENU_ADD, "Add to voice favorites"),
         (MENU_REMOVE, "Remove from voice favorites"),
      ] {
         match menus::add(tag, On::Channel, &menu_row(label)) {
            Ok(action) => menus.push(action),
            Err(err) => app::note(&format!("no channel menu row: {}", err.name())),
         }
      }
      let rules = if lists::powers(Which::Channels).mark {
         lists::rules(Which::Channels).ok()
      } else {
         None
      };
      let command = commands::add(
         COMMAND,
         "voicefav",
         "Show your favorite voice channels and who is inside",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("no /voicefav: {err:?}")))
      .ok();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.menus = menus;
         state.rules = rules;
         state.command = command;
         state.marks_on = opts::flag("marks", true);
      });
      learn_voice_rooms().await;
      apply_marks();
      Ok(())
   }

   async fn heard(tag: u32, payload: &Heard) {
      if tag == HOOK_CHANNELS {
         learn_channel(payload);
         return;
      }
      let changes = voice::handle(&payload.name.clone(), payload);
      let touches = changes.iter().any(|change| {
         [change.before, change.after]
            .iter()
            .flatten()
            .any(|state| is_favorite(state.channel))
      });
      if touches {
         marks_soon();
      }
   }

   async fn later(tag: u32, _id: u64) {
      if tag == HOOK_MARKS {
         app::sleep(MARK_DELAY_MS).await;
         MARKING.set(false);
         apply_marks();
         refresh().await;
      }
   }

   fn row_fits(tag: u32, _target: On, id: u64) -> bool {
      let voice_room = STATE.with_borrow(|state| state.voice_rooms.contains(&id));
      match tag {
         MENU_ADD => voice_room && !is_favorite(id),
         MENU_REMOVE => is_favorite(id),
         _ => false,
      }
   }

   async fn row_chosen(tag: u32, _child: Option<u32>, _target: On, id: u64) {
      match tag {
         MENU_ADD => add_favorite(id).await,
         MENU_REMOVE => remove_favorite(id).await,
         _ => {},
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open().await;
      commands::Answer::Nothing
   }

   async fn changed(key: String, _value: options::Value) {
      if key == "marks" {
         STATE.with_borrow_mut(|state| state.marks_on = opts::flag("marks", true));
         apply_marks();
      }
   }

   async fn pressed(key: String) {
      if key == "open" {
         open().await;
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => page::close(),
         (tag, Touch::Pressed) if tag >= DROP_ROWS => {
            if let Some(favorite) = favorite_at(tag - DROP_ROWS) {
               remove_favorite(favorite.channel).await;
            }
         },
         (tag, Touch::Pressed) if tag >= OPEN_ROWS => {
            if let Some(favorite) = favorite_at(tag - OPEN_ROWS)
               && travel::to_channel(favorite.guild, favorite.channel).is_err()
            {
               screen::toast("Couldn't open that channel");
            }
         },
         _ => {},
      }
   }
}
