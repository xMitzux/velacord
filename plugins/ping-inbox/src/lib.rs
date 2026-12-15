mod cache;
mod clock;
mod kit;
mod notice;
mod opts;
mod page;

use std::{
   cell::{
      Cell as Flag,
      RefCell,
   },
   collections::{
      HashMap,
      HashSet,
   },
};

use exports::velacord::plugin::{
   commands_handler::Outcome,
   ui_handler::Event,
};
use velacord::plugin::{
   commands::{
      Command,
      register,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
      sleep,
   },
   log::{
      Level,
      write,
   },
   navigation::open_message,
   settings::{
      Value as SettingValue,
      define,
   },
   storage,
   types::Place,
   ui::{
      ButtonStyle,
      Node,
      Space,
      TextStyle,
      toast,
   },
};

const HOOK_CREATE: u32 = 1;
const HOOK_DELETE: u32 = 2;
const HOOK_SAVE: u32 = 3;
const COMMAND: u32 = 4;
const PAGE_ROOT: u32 = 10;
const SHOW_OPEN: u32 = 11;
const SHOW_DONE: u32 = 12;
const ALL_DONE: u32 = 13;
const CLEAR_DONE: u32 = 14;
const OPEN_ROWS: u32 = 1000;
const DONE_ROWS: u32 = 3000;
const KEY: &str = "inbox";
const KEEP: usize = 300;
const SHOWN: usize = 50;
const PREVIEW: usize = 200;
const SAVE_DELAY_MS: u32 = 8000;
const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const VIOLET: u32 = 0x7C_5CF6;
const GREEN: u32 = 0x57_F287;
const BLUE: u32 = 0x5B_8DEF;
const AMBER: u32 = 0xF0_B232;

#[derive(Clone, Default, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Item {
   message: u64,
   channel: u64,
   guild:   Option<u64>,
   name:    String,
   kind:    String,
   preview: String,
   place:   String,
   done:    bool,
}

#[derive(Clone, Copy, Default)]
struct Options {
   dms:        bool,
   everyone:   bool,
   roles:      bool,
   auto_done:  bool,
}

#[derive(Default)]
struct State {
   hooks:     Vec<Subscription>,
   command:   Option<Command>,
   options:   Options,
   roles:     HashMap<u64, HashSet<u64>>,
   show_done: bool,
   shown:     Vec<u64>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static ITEMS: RefCell<Option<Vec<Item>>> = const { RefCell::new(None) };
   static SAVING: Flag<bool> = const { Flag::new(false) };
}

fn load_options() -> Options {
   Options {
      dms:       opts::flag("dms", true),
      everyone:  opts::flag("everyone", false),
      roles:     opts::flag("roles", true),
      auto_done: opts::flag("autoDone", true),
   }
}

fn with_items<R>(work: impl FnOnce(&mut Vec<Item>) -> R) -> R {
   ITEMS.with_borrow_mut(|items| {
      let list = items.get_or_insert_with(|| {
         storage::get(KEY)
            .and_then(|text| Vec::<Item>::parse(&text))
            .unwrap_or_default()
      });
      work(list)
   })
}

fn save_soon() {
   if !SAVING.replace(true) {
      defer(HOOK_SAVE, 0);
   }
}

fn save_now() {
   let json = with_items(|items| {
      if items.len() > KEEP {
         let extra = items.len() - KEEP;
         items.drain(..extra);
      }
      items.to_json()
   });
   if let Err(err) = storage::set(KEY, &json) {
      write(Level::Warn, &format!("saving the inbox: {}", err.name()));
      toast("Couldn't save your inbox");
   }
}

fn sent_at(message: u64) -> u64 {
   (message >> 22) + DISCORD_EPOCH
}

async fn my_roles(guild: u64, me: u64) -> HashSet<u64> {
   if let Some(roles) = STATE.with_borrow(|state| state.roles.get(&guild).cloned()) {
      return roles;
   }
   let roles = cache::my_roles(guild, me).await;
   STATE.with_borrow_mut(|state| state.roles.insert(guild, roles.clone()));
   roles
}

async fn on_create(payload: &Payload) {
   let (Some(me), Some(author), Some(channel), Some(message)) =
      (current_user(), payload.author(), payload.channel(), payload.id())
   else {
      return;
   };
   let options = STATE.with_borrow(|state| state.options);
   if author == me {
      if options.auto_done {
         let changed = with_items(|items| {
            let mut changed = false;
            for item in items.iter_mut().filter(|item| item.channel == channel && !item.done) {
               item.done = true;
               changed = true;
            }
            changed
         });
         if changed {
            save_soon();
            refresh();
         }
      }
      return;
   }
   let json = payload.json();
   let guild = notice::guild_of(&json);
   let kind = match notice::classify(&json, me) {
      notice::Ping::Direct if options.dms => "Direct message",
      notice::Ping::Group if options.dms => "Group chat",
      notice::Ping::Mention => "Mentioned you",
      notice::Ping::Reply => "Replied to you",
      notice::Ping::Everyone if options.everyone => "@everyone",
      notice::Ping::Role if options.roles => {
         let Some(guild) = guild else {
            return;
         };
         let mine = my_roles(guild, me).await;
         if !notice::role_mentions(&json).iter().any(|role| mine.contains(role)) {
            return;
         }
         "Mentioned your role"
      },
      _ => return,
   };
   if with_items(|items| items.iter().any(|item| item.message == message)) {
      return;
   }
   let place = match guild {
      Some(guild) => cache::place_label(channel, Some(guild)).await,
      None => String::new(),
   };
   with_items(|items| {
      items.push(Item {
         message,
         channel,
         guild,
         name: notice::author_name(&json),
         kind: kind.to_owned(),
         preview: notice::preview(&json, PREVIEW),
         place,
         done: false,
      });
   });
   save_soon();
   refresh();
}

fn on_delete(payload: &Payload) {
   let Some(message) = payload.id() else {
      return;
   };
   let removed = with_items(|items| {
      let before = items.len();
      items.retain(|item| item.message != message);
      before != items.len()
   });
   if removed {
      save_soon();
      refresh();
   }
}

fn build() -> Option<Node> {
   let column = kit::column(0, Space::Md)?;
   let show_done = STATE.with_borrow(|state| state.show_done);
   let items = with_items(|items| items.clone());
   let open_count = items.iter().filter(|item| !item.done).count();
   let tiles = kit::row(0, Space::Sm)?;
   kit::add(&tiles, kit::stat("Waiting for you", &open_count.to_string(), None, Some(AMBER)));
   kit::add(&tiles, kit::stat("Done", &(items.len() - open_count).to_string(), None, Some(GREEN)));
   column.insert(&tiles, None);
   let tabs = kit::row(0, Space::Sm)?;
   kit::add(
      &tabs,
      kit::button(SHOW_OPEN, "Show what is waiting", if show_done { ButtonStyle::Secondary } else { ButtonStyle::Primary }),
   );
   kit::add(
      &tabs,
      kit::button(SHOW_DONE, "Show what is done", if show_done { ButtonStyle::Primary } else { ButtonStyle::Secondary }),
   );
   column.insert(&tabs, None);
   let list = items
      .iter()
      .filter(|item| item.done == show_done)
      .rev()
      .take(SHOWN)
      .collect::<Vec<_>>();
   if list.is_empty() {
      kit::add(
         &column,
         kit::text(
            if show_done {
               "Nothing marked as done yet."
            } else {
               "All caught up. New mentions, replies and direct messages show up here."
            },
            TextStyle::Muted,
         ),
      );
   }
   let mut shown = Vec::new();
   for (index, item) in (0u32..).zip(list) {
      let accent = match item.kind.as_str() {
         "Direct message" | "Group chat" => BLUE,
         _ => VIOLET,
      };
      let card = kit::card(Some(&format!("{} \u{b7} {}", item.name, item.kind)), Some(accent))?;
      kit::add(&card, kit::text(&item.preview, TextStyle::Body));
      let when = clock::stamp(sent_at(item.message));
      let meta = if item.place.is_empty() { when } else { format!("{} \u{b7} {when}", item.place) };
      kit::add(&card, kit::text(&meta, TextStyle::Muted));
      let buttons = kit::row(0, Space::Sm)?;
      kit::add(&buttons, kit::button(OPEN_ROWS + index, "Open message", ButtonStyle::Secondary));
      kit::add(
         &buttons,
         kit::button(DONE_ROWS + index, if item.done { "Move back to waiting" } else { "Mark as done" }, ButtonStyle::Ghost),
      );
      card.insert(&buttons, None);
      column.insert(&card, None);
      shown.push(item.message);
   }
   STATE.with_borrow_mut(|state| state.shown = shown);
   let footer = kit::row(0, Space::Sm)?;
   if show_done {
      kit::add(&footer, kit::button(CLEAR_DONE, "Delete everything done", ButtonStyle::Danger));
   } else {
      kit::add(&footer, kit::button(ALL_DONE, "Mark everything as done", ButtonStyle::Secondary));
   }
   column.insert(&footer, None);
   Some(column)
}

fn refresh() {
   if page::is_open() {
      page::fill(build());
   }
}

fn open() {
   STATE.with_borrow_mut(|state| state.show_done = false);
   if page::open("Inbox", PAGE_ROOT) {
      page::fill(build());
   }
}

fn shown_item(index: u32) -> Option<Item> {
   let message = STATE.with_borrow(|state| state.shown.get(index as usize).copied())?;
   with_items(|items| items.iter().find(|item| item.message == message).cloned())
}

fn toggle_done(message: u64) {
   with_items(|items| {
      if let Some(item) = items.iter_mut().find(|item| item.message == message) {
         item.done = !item.done;
      }
   });
   save_soon();
   refresh();
}

struct PingInbox;

#[velacord_sdk::plugin(
   grants: [gateway, navigation],
   description: "Collects your mentions, replies and direct messages in one inbox you can tick off, kept across restarts, with /inbox",
   version: "1.0.1",
   author: "Velacord",
   warning: "Saves your last 300 mentions, replies and direct messages on this PC, with the sender and up to 200 characters of each",
   enabled: false,
)]
impl Plugin for PingInbox {
   async fn init() -> Result<(), String> {
      define(&[
         opts::switch("dms", "Direct messages", "Put direct messages and group chats in the inbox", true),
         opts::switch("roles", "Role mentions", "Put mentions of your roles in the inbox", true),
         opts::switch("everyone", "@everyone and @here", "Put @everyone and @here pings in the inbox", false),
         opts::switch(
            "autoDone",
            "Done when I answer",
            "Mark everything in a chat as done once you write there",
            true,
         ),
         opts::button("open", "Open the inbox", "Shows your mentions, replies and direct messages"),
      ]);
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = vec![
         subscribe(HOOK_CREATE, "MESSAGE_CREATE", all)
            .map_err(|_| "This Discord version doesn't share new messages with plugins".to_owned())?,
      ];
      match subscribe(HOOK_DELETE, "MESSAGE_DELETE", all) {
         Ok(hook) => hooks.push(hook),
         Err(err) => write(Level::Info, &format!("deleted messages stay in the inbox: {err:?}")),
      }
      let command = register(COMMAND, "inbox", "Open your inbox of mentions, replies and direct messages", None)
         .inspect_err(|err| write(Level::Info, &format!("no /inbox: {err:?}")))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
         state.options = load_options();
      });
      Ok(())
   }

   async fn gateway_event(tag: u32, payload: &Payload) {
      match tag {
         HOOK_CREATE => on_create(payload).await,
         HOOK_DELETE => on_delete(payload),
         _ => {},
      }
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         sleep(SAVE_DELAY_MS).await;
         SAVING.set(false);
         save_now();
      }
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open();
      Outcome::None
   }

   async fn setting_changed(_key: String, _value: SettingValue) {
      STATE.with_borrow_mut(|state| state.options = load_options());
   }

   async fn setting_pressed(key: String) {
      if key == "open" {
         open();
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => page::close(),
         (SHOW_OPEN, Event::Press) => {
            STATE.with_borrow_mut(|state| state.show_done = false);
            refresh();
         },
         (SHOW_DONE, Event::Press) => {
            STATE.with_borrow_mut(|state| state.show_done = true);
            refresh();
         },
         (ALL_DONE, Event::Press) => {
            let count = with_items(|items| {
               let mut count = 0;
               for item in items.iter_mut().filter(|item| !item.done) {
                  item.done = true;
                  count += 1;
               }
               count
            });
            save_soon();
            refresh();
            toast(&format!("Marked {} as done", cache::plural(count, "item", "items")));
         },
         (CLEAR_DONE, Event::Press) => {
            with_items(|items| items.retain(|item| !item.done));
            save_now();
            refresh();
            toast("Deleted everything done");
         },
         (tag, Event::Press) if tag >= DONE_ROWS => {
            if let Some(item) = shown_item(tag - DONE_ROWS) {
               toggle_done(item.message);
            }
         },
         (tag, Event::Press) if tag >= OPEN_ROWS => {
            if let Some(item) = shown_item(tag - OPEN_ROWS) {
               match open_message(item.guild, item.channel, item.message) {
                  Ok(()) => {
                     if !item.done {
                        toggle_done(item.message);
                     }
                  },
                  Err(err) => {
                     write(Level::Info, &format!("opening a message: {}", err.name()));
                     toast("Couldn't open that message");
                  },
               }
            }
         },
         _ => {},
      }
   }
}
