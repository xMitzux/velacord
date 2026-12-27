use std::{
   cell::RefCell,
   collections::BTreeSet,
};

use exports::velacord::plugin::ui_handler::Event as UiEvent;
use velacord::plugin::{
   entities::Message,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   lists::{
      Rules,
      SideList,
      rules_for,
   },
   log::{
      Level,
      write,
   },
   storage,
   stores::sql,
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      Button,
      ButtonStyle,
      Choice,
      Component,
      Decorator,
      MessageAction,
      Mounted,
      Node,
      Rendered,
      UiError,
      add_message_action,
      decorate,
      mount,
   },
};
use velacord_sdk::{
   Decoration,
   Event,
   Slot,
};

const BUTTONS: [Slot; 6] = [
   Slot::ComposerActions,
   Slot::AccountActions,
   Slot::HeaderActions,
   Slot::ServerList,
   Slot::GifPicker,
   Slot::SettingsPage,
];
const DECORATIONS: [Decoration; 13] = [
   Decoration::MessageContent,
   Decoration::MessageContentMarkup,
   Decoration::MessageContentAbove,
   Decoration::MessageHeader,
   Decoration::MessageText,
   Decoration::MemberName,
   Decoration::AuthorName,
   Decoration::AuthorRole,
   Decoration::ChannelStart,
   Decoration::ChannelEnd,
   Decoration::ServerTooltip,
   Decoration::MentionName,
   Decoration::ReactionFaces,
];
const SIDE_LISTS: [(&str, SideList); 4] = [
   ("servers", SideList::Servers),
   ("direct-messages", SideList::DirectMessages),
   ("channels", SideList::Channels),
   ("members", SideList::Members),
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
   buttons:      Vec<(Node, Mounted)>,
   decorators:   Vec<Decorator>,
   rules:        Vec<Rules>,
   menu:         Option<Action>,
   subscription: Option<Subscription>,
}

thread_local! {
   static PROBE: RefCell<Probe> = RefCell::default();
}

fn say(line: &str) {
   let new = PROBE.with_borrow_mut(|probe| probe.said.insert(line.to_owned()));
   if new {
      write(Level::Info, &format!("canary: {line}"));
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

fn hang_button(tag: u32, slot: Slot) -> Result<(Node, Mounted), UiError> {
   let button = Node::create(
      tag,
      &Component::Button(Button {
         label:    format!("Canary: {}", slot.name()),
         icon:     Some(Icon::Svg(ICON.to_owned())),
         style:    ButtonStyle::Icon,
         active:   false,
         disabled: false,
      }),
   )?;
   let mounted = mount(slot.name(), &button)?;
   Ok((button, mounted))
}

fn try_buttons() -> Vec<(Node, Mounted)> {
   tagged(&BUTTONS, FIRST_BUTTON)
      .filter_map(|(tag, slot)| report(&format!("button {}", slot.name()), hang_button(tag, slot)))
      .collect()
}

fn try_decorations() -> Vec<Decorator> {
   tagged(&DECORATIONS, FIRST_DECORATION)
      .filter_map(|(tag, decoration)| {
         report(
            &format!("decoration {}", decoration.name()),
            decorate(tag, decoration.name(), 0),
         )
      })
      .collect()
}

fn try_side_lists() -> Vec<Rules> {
   SIDE_LISTS
      .into_iter()
      .filter_map(|(name, list)| report(&format!("side list {name}"), rules_for(list)))
      .collect()
}

fn try_menu() -> Option<Action> {
   let row = MessageAction {
      row:         Choice {
         label:  "Canary".to_owned(),
         icon:   Some(Icon::Svg(ICON.to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: false,
      children:    Vec::new(),
   };
   report(MENU_PLACE, add_message_action(MENU_ROW, &row))
}

fn try_gateway() -> Option<Subscription> {
   let everything = Filter {
      channel: None,
      guild:   None,
      author:  None,
   };
   report(
      "gateway",
      subscribe(NEW_MESSAGES, Event::MessageCreate.name(), everything),
   )
}

fn store_and_read_back() -> Result<(), String> {
   storage::set(STORAGE_KEY, STORAGE_VALUE)?;
   let read = storage::get(STORAGE_KEY);
   storage::delete(STORAGE_KEY);
   if read.as_deref() == Some(STORAGE_VALUE) {
      Ok(())
   } else {
      Err("value-changed".to_owned())
   }
}

async fn try_cache() {
   for table in CACHE_TABLES {
      let answer = sql(format!("SELECT k FROM {table} LIMIT 1"), Vec::new()).await;
      report(&format!("cache {table}"), answer);
   }
}

struct Canary;

#[velacord_sdk::plugin(
   grants: [gateway],
   description: "Asks for everything plugins need from Discord and writes to the log what works. Only for our own tests",
   version: "0.1.1",
   author: "Velacord",
   unlisted: true,
)]
impl Plugin for Canary {
   async fn init() -> Result<(), String> {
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

   fn render(tag: u32, _id: u64) -> Option<Rendered> {
      if let Some(decoration) = place_at(&DECORATIONS, FIRST_DECORATION, tag) {
         say(&format!("drew decoration {}", decoration.name()));
      }
      None
   }

   async fn ui_event(tag: u32, event: UiEvent, _place: Place) {
      if let (UiEvent::Press, Some(slot)) = (event, place_at(&BUTTONS, FIRST_BUTTON, tag)) {
         say(&format!("pressed button {}", slot.name()));
      }
   }

   async fn message_action(_tag: u32, _child: Option<u32>, _message: &Message) {
      say(&format!("pressed {MENU_PLACE}"));
   }

   async fn gateway_event(_tag: u32, _payload: &Payload) {
      say("heard gateway");
   }
}
