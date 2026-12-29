use std::{
   cell::RefCell,
   collections::BTreeSet,
};

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Trouble,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   lists::{
      self,
      RuleSet,
      Which,
   },
   marks::{
      self,
      Drawing,
      Marker,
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
   screen::{
      self,
      Shown,
      Slot,
   },
   store,
   view::{
      self,
      Button,
      ButtonLook,
      Node,
      Part,
   },
};

const BUTTONS: [Slot; 6] = [
   Slot::ServerList,
   Slot::HeaderActions,
   Slot::ComposerActions,
   Slot::GifPicker,
   Slot::AccountActions,
   Slot::SettingsPage,
];
const DECORATIONS: [Place; 13] = [
   Place::MessageContent,
   Place::MessageContentMarkup,
   Place::MessageContentAbove,
   Place::MessageHeader,
   Place::MessageText,
   Place::MemberName,
   Place::AuthorName,
   Place::AuthorRole,
   Place::ChannelStart,
   Place::ChannelEnd,
   Place::ServerTooltip,
   Place::MentionName,
   Place::ReactionFaces,
];
const SIDE_LISTS: [(&str, Which); 4] = [
   ("servers", Which::Servers),
   ("direct-messages", Which::Chats),
   ("channels", Which::Channels),
   ("members", Which::Members),
];
const CACHE_TABLES: [&str; 3] = ["messages", "channels", "guilds"];
const MENU_ROW: u32 = 1;
const NEW_MESSAGES: u32 = 2;
const FIRST_BUTTON: u32 = 100;
const FIRST_DECORATION: u32 = 200;
const MENU_PLACE: &str = "message menu";
const STORAGE_KEY: &str = "probe";
const STORAGE_VALUE: &str = "{\"kept\":true}";
const ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><circle cx="10" cy="8" r="5"/><path d="M14 6l7 2-7 3zM6 12h9v4l-4 6H8z"/></svg>"#;

#[derive(Default)]
struct Probe {
   said:         BTreeSet<String>,
   buttons:      Vec<(Node, Shown)>,
   decorators:   Vec<Marker>,
   rules:        Vec<RuleSet>,
   menu:         Option<Entry>,
   subscription: Option<Listener>,
}

thread_local! {
   static PROBE: RefCell<Probe> = RefCell::default();
}

fn say(line: &str) {
   let new = PROBE.with_borrow_mut(|probe| probe.said.insert(line.to_owned()));
   if new {
      app::note(&format!("canary: {line}"));
   }
}

fn report<T, E: Into<String>>(place: &str, answer: Result<T, E>) -> Option<T> {
   match answer {
      Ok(given) => {
         say(&format!("got {place}"));
         Some(given)
      },
      Err(error) => {
         say(&format!("refused {place}: {}", error.into()));
         None
      },
   }
}

fn tagged<T: Copy>(places: &[T], first: u32) -> impl Iterator<Item = (u32, T)> + use<'_, T> {
   (first..).zip(places.iter().copied())
}

fn place_at<T: Copy>(places: &[T], first: u32, tag: u32) -> Option<T> {
   tagged(places, first).find_map(|(known, place)| (known == tag).then_some(place))
}

fn hang_button(tag: u32, slot: Slot) -> Result<(Node, Shown), Trouble> {
   let button = Node::new(
      tag,
      &Part::Button(Button {
         label:    format!("Canary: {}", slot.name()),
         icon:     Some(Icon::Drawn(ICON.to_owned())),
         look:     ButtonLook::Symbol,
         active:   false,
         disabled: false,
      }),
   )?;
   let mounted = screen::place(slot, &button)?;
   Ok((button, mounted))
}

fn try_buttons() -> Vec<(Node, Shown)> {
   tagged(&BUTTONS, FIRST_BUTTON)
      .filter_map(|(tag, slot)| report(&format!("button {}", slot.name()), hang_button(tag, slot)))
      .collect()
}

fn try_decorations() -> Vec<Marker> {
   tagged(&DECORATIONS, FIRST_DECORATION)
      .filter_map(|(tag, decoration)| {
         report(
            &format!("decoration {}", decoration.name()),
            marks::add(tag, decoration, 0),
         )
      })
      .collect()
}

fn try_side_lists() -> Vec<RuleSet> {
   SIDE_LISTS
      .into_iter()
      .filter_map(|(name, list)| report(&format!("side list {name}"), lists::rules(list)))
      .collect()
}

fn try_menu() -> Option<Entry> {
   let row = Row {
      face:       Choice {
         label:  "Canary".to_owned(),
         icon:   Some(Icon::Drawn(ICON.to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: false,
      children:   Vec::new(),
   };
   report(MENU_PLACE, menus::add(MENU_ROW, Menu::Message, &row))
}

fn try_gateway() -> Option<Listener> {
   let everything = Only::ALL;
   report(
      "gateway",
      events::listen(NEW_MESSAGES, Event::MessageCreate, everything),
   )
}

fn store_and_read_back() -> Result<(), String> {
   store::write(STORAGE_KEY, STORAGE_VALUE)?;
   let read = store::read(STORAGE_KEY);
   store::forget(STORAGE_KEY);
   if read.as_deref() == Some(STORAGE_VALUE) {
      Ok(())
   } else {
      Err("value-changed".to_owned())
   }
}

async fn try_cache() {
   for table in CACHE_TABLES {
      let answer = past::ask(format!("SELECT k FROM {table} LIMIT 1"), Vec::new()).await;
      report(&format!("cache {table}"), answer);
   }
}

struct Canary;

#[velacord_sdk::plugin(
   description: "Asks for everything plugins need from Discord and writes to the log what works. Only for our own tests",
   version: "0.1.1",
   author: "Velacord",
   unlisted: true,
)]
impl Plugin for Canary {
   async fn start() -> Result<(), String> {
      let buttons = try_buttons();
      let decorators = try_decorations();
      let rules = try_side_lists();
      let menu = try_menu();
      let subscription = try_gateway();
      PROBE.with_borrow_mut(|probe| {
         probe.buttons = buttons;
         probe.decorators = decorators;
         probe.rules = rules;
         probe.menu = menu;
         probe.subscription = subscription;
      });
      report("storage", store_and_read_back());
      try_cache().await;
      Ok(())
   }

   fn draw(tag: u32, _id: u64) -> Option<Drawing> {
      if let Some(decoration) = place_at(&DECORATIONS, FIRST_DECORATION, tag) {
         say(&format!("drew decoration {}", decoration.name()));
      }
      None
   }

   async fn touched(tag: u32, event: view::Touch, _place: Spot) {
      if let (view::Touch::Pressed, Some(slot)) = (event, place_at(&BUTTONS, FIRST_BUTTON, tag)) {
         say(&format!("pressed button {}", slot.name()));
      }
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, _message: &Message) {
      say(&format!("pressed {MENU_PLACE}"));
   }

   async fn heard(_tag: u32, _payload: &Heard) {
      say("heard gateway");
   }
}
