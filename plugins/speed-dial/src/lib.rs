use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   navigation::{
      NavigationError,
      open_channel,
   },
   storage,
   stores::{
      Cell,
      sql,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      Choice,
      MenuAction,
      MenuTarget,
      Mounted,
      Shortcut,
      add_menu_action,
      add_shortcut,
      toast,
   },
};

const SLOTS: u8 = 9;
const ADD_ROW: u32 = 1;
const DIAL_COMMAND: u32 = 2;
const KEY_BASE: u32 = 100;

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "keys",
      title = "Alt+number opens a slot",
      description = "Alt+1 to Alt+9 open the chats saved in those slots",
      default = true
   )]
   keys: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Slot {
   guild:   Option<u64>,
   channel: u64,
}

thread_local! {
   static ROW: RefCell<Option<Action>> = const { RefCell::new(None) };
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
   static KEYS: RefCell<Vec<Mounted>> = const { RefCell::new(Vec::new()) };
}

fn slot_key(number: u8) -> String {
   format!("slot-{number}")
}

fn load_slot(number: u8) -> Option<Slot> {
   let saved = Value::parse(&storage::get(&slot_key(number))?)?;
   let id = |key: &str| {
      saved
         .get(key)
         .and_then(|value| value.text().and_then(|text| text.parse().ok()).or_else(|| value.unsigned()))
   };
   Some(Slot {
      guild:   id("guild").filter(|&guild: &u64| guild != 0),
      channel: id("channel")?,
   })
}

fn save_slot(number: u8, slot: Slot) -> bool {
   let json = format!("{{\"guild\":\"{}\",\"channel\":\"{}\"}}", slot.guild.unwrap_or(0), slot.channel);
   match storage::set(&slot_key(number), &json) {
      Ok(()) => true,
      Err(err) => {
         write(Level::Warn, &format!("speed-dial: saving slot {number}: {}", err.name()));
         false
      },
   }
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Integer(number) => Some(number.to_string()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
   .filter(|text| !text.trim().is_empty())
}

async fn first_row(query: &str, args: Vec<String>) -> Vec<Cell> {
   match sql(query.to_owned(), args).await {
      Ok(rows) => rows.rows.into_iter().next().unwrap_or_default(),
      Err(err) => {
         write(Level::Warn, &format!("speed-dial: lookup: {err}"));
         Vec::new()
      },
   }
}

async fn guild_of(channel: u64) -> Option<Option<u64>> {
   let row = first_row("SELECT k FROM channels WHERE k LIKE ? LIMIT 1", vec![format!("%:{channel:020}")]).await;
   let key = cell_text(row.first())?;
   let guild = key.split(':').next()?.parse::<u64>().ok()?;
   Some((guild != 0).then_some(guild))
}

async fn label_of(slot: Slot) -> String {
   let key = format!("{:020}:{:020}", slot.guild.unwrap_or(0), slot.channel);
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.name'), json_extract(CAST(v AS TEXT), '$.recipient_ids[0]') FROM \
       channels WHERE k = ? LIMIT 1",
      vec![key],
   )
   .await;
   if let Some(name) = cell_text(row.first()) {
      return if slot.guild.is_some() { format!("#{name}") } else { name };
   }
   if let Some(user) = cell_text(row.get(1)).and_then(|id| id.parse::<u64>().ok()) {
      let person = first_row(
         "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), json_extract(CAST(v AS TEXT), '$.username') FROM \
          users WHERE k = ? LIMIT 1",
         vec![format!("{user:020}")],
      )
      .await;
      if let Some(name) = cell_text(person.first()).or_else(|| cell_text(person.get(1))) {
         return format!("your chat with {name}");
      }
   }
   "that chat".to_owned()
}

async fn open_slot(number: u8) {
   let Some(slot) = load_slot(number) else {
      toast(&format!("Speed dial {number} is empty. Right-click a channel and pick Add to speed dial"));
      return;
   };
   match open_channel(slot.guild, slot.channel) {
      Ok(()) => toast(&format!("Opening {}", label_of(slot).await)),
      Err(NavigationError::TooFast) => toast("One moment, still opening"),
      Err(err) => {
         write(Level::Warn, &format!("speed-dial: open: {}", err.name()));
         toast("Couldn't open that chat, maybe you left it");
      },
   }
}

async fn store(number: u8, slot: Slot) {
   if save_slot(number, slot) {
      toast(&format!("Saved {} to speed dial {number} (Alt+{number})", label_of(slot).await));
   } else {
      toast("Couldn't save the speed dial, please try again");
   }
}

fn free_slot(channel: u64) -> Result<u8, u8> {
   let mut free = None;
   for number in 1..=SLOTS {
      match load_slot(number) {
         Some(slot) if slot.channel == channel => return Err(number),
         Some(_) => {},
         None => {
            if free.is_none() {
               free = Some(number);
            }
         },
      }
   }
   free.ok_or(0)
}

async fn listing() -> String {
   let mut lines = Vec::new();
   for number in 1..=SLOTS {
      if let Some(slot) = load_slot(number) {
         lines.push(format!("{number}: {}", label_of(slot).await));
      }
   }
   if lines.is_empty() {
      return "Speed dial is empty. Right-click a channel and pick Add to speed dial, or type /dial save 1".to_owned();
   }
   format!("Speed dial\n{}\nOpen with Alt+number or /dial 2", lines.join("\n"))
}

fn slot_number(text: &str) -> Option<u8> {
   text.trim().parse::<u8>().ok().filter(|number| (1..=SLOTS).contains(number))
}

fn set_keys(on: bool) {
   if !on {
      KEYS.set(Vec::new());
      return;
   }
   if KEYS.with_borrow(|keys| !keys.is_empty()) {
      return;
   }
   let mut keys = Vec::new();
   for number in 1..=SLOTS {
      let shortcut = Shortcut {
         key:   number.to_string(),
         ctrl:  false,
         shift: false,
         alt:   true,
      };
      match add_shortcut(KEY_BASE + u32::from(number), &shortcut) {
         Ok(held) => keys.push(held),
         Err(err) => {
            write(Level::Info, &format!("speed-dial: no Alt+{number}: {}", err.name()));
            break;
         },
      }
   }
   KEYS.set(keys);
}

struct SpeedDial;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [gateway, navigation],
   description: "Saves up to nine chats to speed dial slots that open with Alt+1 to Alt+9 or /dial",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for SpeedDial {
   async fn init() -> Result<(), String> {
      let row = MenuAction {
         row:         Choice {
            label:  "Add to speed dial".to_owned(),
            icon:   Some(Icon::Mana("PhoneCall".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    Vec::new(),
      };
      match add_menu_action(ADD_ROW, MenuTarget::Channel, &row) {
         Ok(action) => ROW.set(Some(action)),
         Err(err) => write(Level::Info, &format!("speed-dial: no channel menu row: {}", err.name())),
      }
      match register(DIAL_COMMAND, "dial", "Open, save or list your speed dial chats", None) {
         Ok(command) => COMMAND.set(Some(command)),
         Err(err) => write(Level::Info, &format!("speed-dial: no command: {}", err.name())),
      }
      set_keys(Options::load().keys);
      Ok(())
   }

   async fn menu_action(_tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      match free_slot(id) {
         Ok(number) => {
            let Some(guild) = guild_of(id).await else {
               toast("Couldn't find that channel");
               return;
            };
            store(number, Slot {
               guild,
               channel: id,
            })
            .await;
         },
         Err(0) => toast("All nine speed dial slots are full. Free one with /dial clear 1"),
         Err(number) => toast(&format!("Already on speed dial {number} (Alt+{number})")),
      }
   }

   async fn command(_tag: u32, args: String, place: Place) -> Outcome {
      let words = args.split_whitespace().collect::<Vec<_>>();
      match words.as_slice() {
         [] | ["list"] => return Outcome::Reply(listing().await),
         [number] => {
            match slot_number(number) {
               Some(number) => open_slot(number).await,
               None => toast("Use /dial 1 to 9, /dial save 1 or /dial clear 1"),
            }
         },
         ["save" | "set", number] => {
            match (slot_number(number), place.channel) {
               (Some(number), Some(channel)) => {
                  store(number, Slot {
                     guild: place.guild,
                     channel,
                  })
                  .await;
               },
               (None, _) => toast("Pick a slot from 1 to 9"),
               (_, None) => toast("Open a chat first"),
            }
         },
         ["clear" | "remove", number] => {
            match slot_number(number) {
               Some(number) => {
                  storage::delete(&slot_key(number));
                  toast(&format!("Speed dial {number} is free again"));
               },
               None => toast("Pick a slot from 1 to 9"),
            }
         },
         _ => toast("Use /dial 1 to 9, /dial save 1 or /dial clear 1"),
      }
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      if !matches!(event, Event::Press) || tag <= KEY_BASE {
         return;
      }
      if let Some(number) = u8::try_from(tag - KEY_BASE).ok().filter(|number| (1..=SLOTS).contains(number)) {
         open_slot(number).await;
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      set_keys(options.keys);
   }
}
