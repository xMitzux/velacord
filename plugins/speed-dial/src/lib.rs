use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Spot,
   Tree,
   Trouble,
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   menus::{
      self,
      Choice,
      Entry,
      On,
      Row,
   },
   past::{
      self,
      Cell,
   },
   screen::{
      self,
      Keys,
      Shown,
   },
   store,
   travel,
   view::Touch,
};

const SLOTS: u8 = 9;
const ADD_ROW: u32 = 1;
const DIAL_COMMAND: u32 = 2;
const KEY_BASE: u32 = 100;

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "keys",
      title = "Alt+number opens a slot",
      about = "Alt+1 to Alt+9 open the chats saved in those slots",
      usual = true
   )]
   keys: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Slot {
   guild:   Option<u64>,
   channel: u64,
}

thread_local! {
   static ROW: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
   static KEYS: RefCell<Vec<Shown>> = const { RefCell::new(Vec::new()) };
}

fn slot_key(number: u8) -> String {
   format!("slot-{number}")
}

fn load_slot(number: u8) -> Option<Slot> {
   let saved = Tree::parse(&store::read(&slot_key(number))?)?;
   let id = |key: &str| {
      saved.field(key).and_then(|value| {
         value
            .as_text()
            .and_then(|text| text.parse().ok())
            .or_else(|| value.as_id())
      })
   };
   Some(Slot {
      guild:   id("guild").filter(|&guild: &u64| guild != 0),
      channel: id("channel")?,
   })
}

fn save_slot(number: u8, slot: Slot) -> bool {
   let json = format!(
      "{{\"guild\":\"{}\",\"channel\":\"{}\"}}",
      slot.guild.unwrap_or(0),
      slot.channel
   );
   match store::write(&slot_key(number), &json) {
      Ok(()) => true,
      Err(err) => {
         app::warn(&format!("speed-dial: saving slot {number}: {}", err.name()));
         false
      },
   }
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Whole(number) => Some(number.to_string()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
   .filter(|text| !text.trim().is_empty())
}

async fn first_row(query: &str, args: Vec<String>) -> Vec<Cell> {
   match past::ask(query.to_owned(), args).await {
      Ok(rows) => rows.rows.into_iter().next().unwrap_or_default(),
      Err(err) => {
         app::warn(&format!("speed-dial: lookup: {err}"));
         Vec::new()
      },
   }
}

async fn guild_of(channel: u64) -> Option<Option<u64>> {
   let row = first_row("SELECT k FROM channels WHERE k LIKE ? LIMIT 1", vec![
      format!("%:{channel:020}"),
   ])
   .await;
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
      return if slot.guild.is_some() {
         format!("#{name}")
      } else {
         name
      };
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
      screen::toast(&format!(
         "Speed dial {number} is empty. Right-click a channel and pick Add to speed dial"
      ));
      return;
   };
   match travel::to_channel(slot.guild, slot.channel) {
      Ok(()) => screen::toast(&format!("Opening {}", label_of(slot).await)),
      Err(Trouble::TooSoon) => screen::toast("One moment, still opening"),
      Err(err) => {
         app::warn(&format!("speed-dial: open: {}", err.name()));
         screen::toast("Couldn't open that chat, maybe you left it");
      },
   }
}

async fn store(number: u8, slot: Slot) {
   if save_slot(number, slot) {
      screen::toast(&format!(
         "Saved {} to speed dial {number} (Alt+{number})",
         label_of(slot).await
      ));
   } else {
      screen::toast("Couldn't save the speed dial, please try again");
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
   format!(
      "Speed dial\n{}\nOpen with Alt+number or /dial 2",
      lines.join("\n")
   )
}

fn slot_number(text: &str) -> Option<u8> {
   text
      .trim()
      .parse::<u8>()
      .ok()
      .filter(|number| (1..=SLOTS).contains(number))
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
      let shortcut = Keys {
         key:   number.to_string(),
         ctrl:  false,
         shift: false,
         alt:   true,
      };
      match screen::shortcut(KEY_BASE + u32::from(number), &shortcut) {
         Ok(held) => keys.push(held),
         Err(err) => {
            app::note(&format!("speed-dial: no Alt+{number}: {}", err.name()));
            break;
         },
      }
   }
   KEYS.set(keys);
}

struct SpeedDial;

#[velacord_sdk::plugin(
   options: Options,
   description: "Saves up to nine chats to speed dial slots that open with Alt+1 to Alt+9 or /dial",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for SpeedDial {
   async fn start() -> Result<(), String> {
      let row = Row {
         face:       Choice {
            label:  "Add to speed dial".to_owned(),
            icon:   Some(Icon::Named("PhoneCall".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   Vec::new(),
      };
      match menus::add(ADD_ROW, On::Channel, &row) {
         Ok(action) => ROW.set(Some(action)),
         Err(err) => app::note(&format!("speed-dial: no channel menu row: {}", err.name())),
      }
      match commands::add(
         DIAL_COMMAND,
         "dial",
         "Open, save or list your speed dial chats",
         None,
         &Form::Words,
      ) {
         Ok(command) => COMMAND.set(Some(command)),
         Err(err) => app::note(&format!("speed-dial: no command: {}", err.name())),
      }
      set_keys(Options::load().keys);
      Ok(())
   }

   async fn row_chosen(_tag: u32, _child: Option<u32>, _target: On, id: u64) {
      match free_slot(id) {
         Ok(number) => {
            let Some(guild) = guild_of(id).await else {
               screen::toast("Couldn't find that channel");
               return;
            };
            store(number, Slot { guild, channel: id }).await;
         },
         Err(0) => screen::toast("All nine speed dial slots are full. Free one with /dial clear 1"),
         Err(number) => screen::toast(&format!("Already on speed dial {number} (Alt+{number})")),
      }
   }

   async fn run(
      _tag: u32,
      Call {
         words: args,
         spot: place,
         ..
      }: Call,
   ) -> commands::Answer {
      let words = args.split_whitespace().collect::<Vec<_>>();
      match words.as_slice() {
         [] | ["list"] => return commands::Answer::Reply(listing().await),
         [number] => {
            match slot_number(number) {
               Some(number) => open_slot(number).await,
               None => screen::toast("Use /dial 1 to 9, /dial save 1 or /dial clear 1"),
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
               (None, _) => screen::toast("Pick a slot from 1 to 9"),
               (_, None) => screen::toast("Open a chat first"),
            }
         },
         ["clear" | "remove", number] => {
            match slot_number(number) {
               Some(number) => {
                  store::forget(&slot_key(number));
                  screen::toast(&format!("Speed dial {number} is free again"));
               },
               None => screen::toast("Pick a slot from 1 to 9"),
            }
         },
         _ => screen::toast("Use /dial 1 to 9, /dial save 1 or /dial clear 1"),
      }
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if !matches!(event, Touch::Pressed) || tag <= KEY_BASE {
         return;
      }
      if let Some(number) = u8::try_from(tag - KEY_BASE)
         .ok()
         .filter(|number| (1..=SLOTS).contains(number))
      {
         open_slot(number).await;
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      set_keys(options.keys);
   }
}
