use velacord_sdk::{
   ToJson as _,
   build,
};
mod cache;
mod clock;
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

use velacord_sdk::{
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
   dms:       bool,
   everyone:  bool,
   roles:     bool,
   auto_done: bool,
}

#[derive(Default)]
struct State {
   hooks:     Vec<Listener>,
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
      let list = items.get_or_insert_with(|| store::load::<Vec<Item>>(KEY).unwrap_or_default());
      work(list)
   })
}

fn save_soon() {
   if !SAVING.replace(true) {
      app::later(HOOK_SAVE, 0);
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
   if let Err(err) = store::write(KEY, &json) {
      app::warn(&format!("saving the inbox: {}", err.name()));
      screen::toast("Couldn't save your inbox");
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

async fn on_create(payload: &Heard) {
   let (Some(me), Some(author), Some(channel), Some(message)) = (
      app::me(),
      payload.author(),
      payload.channel(),
      payload.id("id"),
   ) else {
      return;
   };
   let options = STATE.with_borrow(|state| state.options);
   if author == me {
      if options.auto_done {
         let changed = with_items(|items| {
            let mut changed = false;
            for item in items
               .iter_mut()
               .filter(|item| item.channel == channel && !item.done)
            {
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
   let json = payload;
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
         if !notice::role_mentions(&json)
            .iter()
            .any(|role| mine.contains(role))
         {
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

fn on_delete(payload: &Heard) {
   let Some(message) = payload.id("id") else {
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
   let column = build::column(0, Gap::Medium)?;
   let show_done = STATE.with_borrow(|state| state.show_done);
   let items = with_items(|items| items.clone());
   let open_count = items.iter().filter(|item| !item.done).count();
   let tiles = build::row(0, Gap::Small)?;
   build::add(
      &tiles,
      build::stat(
         "Waiting for you",
         &open_count.to_string(),
         None,
         Some(AMBER),
      ),
   );
   build::add(
      &tiles,
      build::stat(
         "Done",
         &(items.len() - open_count).to_string(),
         None,
         Some(GREEN),
      ),
   );
   column.put(&tiles, None);
   let tabs = build::row(0, Gap::Small)?;
   build::add(
      &tabs,
      build::button(
         SHOW_OPEN,
         "Show what is waiting",
         if show_done {
            ButtonLook::Second
         } else {
            ButtonLook::Main
         },
      ),
   );
   build::add(
      &tabs,
      build::button(
         SHOW_DONE,
         "Show what is done",
         if show_done {
            ButtonLook::Main
         } else {
            ButtonLook::Second
         },
      ),
   );
   column.put(&tabs, None);
   let list = items
      .iter()
      .filter(|item| item.done == show_done)
      .rev()
      .take(SHOWN)
      .collect::<Vec<_>>();
   if list.is_empty() {
      build::add(
         &column,
         build::text(
            if show_done {
               "Nothing marked as done yet."
            } else {
               "All caught up. New mentions, replies and direct messages show up here."
            },
            Lettering::Quiet,
         ),
      );
   }
   let mut shown = Vec::new();
   for (index, item) in (0u32..).zip(list) {
      let accent = match item.kind.as_str() {
         "Direct message" | "Group chat" => BLUE,
         _ => VIOLET,
      };
      let card = build::card(
         Some(&format!("{} \u{b7} {}", item.name, item.kind)),
         Some(accent),
      )?;
      build::add(&card, build::text(&item.preview, Lettering::Normal));
      let when = clock::stamp(sent_at(item.message));
      let meta = if item.place.is_empty() {
         when
      } else {
         format!("{} \u{b7} {when}", item.place)
      };
      build::add(&card, build::text(&meta, Lettering::Quiet));
      let buttons = build::row(0, Gap::Small)?;
      build::add(
         &buttons,
         build::button(OPEN_ROWS + index, "Open message", ButtonLook::Second),
      );
      build::add(
         &buttons,
         build::button(
            DONE_ROWS + index,
            if item.done {
               "Move back to waiting"
            } else {
               "Mark as done"
            },
            ButtonLook::Bare,
         ),
      );
      card.put(&buttons, None);
      column.put(&card, None);
      shown.push(item.message);
   }
   STATE.with_borrow_mut(|state| state.shown = shown);
   let footer = build::row(0, Gap::Small)?;
   if show_done {
      build::add(
         &footer,
         build::button(CLEAR_DONE, "Delete everything done", ButtonLook::Danger),
      );
   } else {
      build::add(
         &footer,
         build::button(ALL_DONE, "Mark everything as done", ButtonLook::Second),
      );
   }
   column.put(&footer, None);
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
   description: "Collects your mentions, replies and direct messages in one inbox you can tick off, kept across restarts, with /inbox",
   version: "1.0.2",
   author: "Velacord",
   warning: "Saves your last 300 mentions, replies and direct messages on this PC, with the sender and up to 200 characters of each",
   enabled: false,
)]
impl Plugin for PingInbox {
   async fn start() -> Result<(), String> {
      options::show(&[
         opts::switch(
            "dms",
            "Direct messages",
            "Put direct messages and group chats in the inbox",
            true,
         ),
         opts::switch(
            "roles",
            "Role mentions",
            "Put mentions of your roles in the inbox",
            true,
         ),
         opts::switch(
            "everyone",
            "@everyone and @here",
            "Put @everyone and @here pings in the inbox",
            false,
         ),
         opts::switch(
            "autoDone",
            "Done when I answer",
            "Mark everything in a chat as done once you write there",
            true,
         ),
         opts::button(
            "open",
            "Open the inbox",
            "Shows your mentions, replies and direct messages",
         ),
      ]);
      let all = Only::ALL;
      let mut hooks = vec![
         events::listen(HOOK_CREATE, "MESSAGE_CREATE", all).map_err(|_| {
            "This Discord version doesn't share new messages with plugins".to_owned()
         })?,
      ];
      match events::listen(HOOK_DELETE, "MESSAGE_DELETE", all) {
         Ok(hook) => hooks.push(hook),
         Err(err) => app::note(&format!("deleted messages stay in the inbox: {err:?}")),
      }
      let command = commands::add(
         COMMAND,
         "inbox",
         "Open your inbox of mentions, replies and direct messages",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("no /inbox: {err:?}")))
      .ok();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
         state.options = load_options();
      });
      Ok(())
   }

   async fn heard(tag: u32, payload: &Heard) {
      match tag {
         HOOK_CREATE => on_create(payload).await,
         HOOK_DELETE => on_delete(payload),
         _ => {},
      }
   }

   async fn later(tag: u32, _id: u64) {
      if tag == HOOK_SAVE {
         app::sleep(SAVE_DELAY_MS).await;
         SAVING.set(false);
         save_now();
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open();
      commands::Answer::Nothing
   }

   async fn changed(_key: String, _value: options::Value) {
      STATE.with_borrow_mut(|state| state.options = load_options());
   }

   async fn pressed(key: String) {
      if key == "open" {
         open();
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => page::close(),
         (SHOW_OPEN, Touch::Pressed) => {
            STATE.with_borrow_mut(|state| state.show_done = false);
            refresh();
         },
         (SHOW_DONE, Touch::Pressed) => {
            STATE.with_borrow_mut(|state| state.show_done = true);
            refresh();
         },
         (ALL_DONE, Touch::Pressed) => {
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
            screen::toast(&format!(
               "Marked {} as done",
               cache::plural(count, "item", "items")
            ));
         },
         (CLEAR_DONE, Touch::Pressed) => {
            with_items(|items| items.retain(|item| !item.done));
            save_now();
            refresh();
            screen::toast("Deleted everything done");
         },
         (tag, Touch::Pressed) if tag >= DONE_ROWS => {
            if let Some(item) = shown_item(tag - DONE_ROWS) {
               toggle_done(item.message);
            }
         },
         (tag, Touch::Pressed) if tag >= OPEN_ROWS => {
            if let Some(item) = shown_item(tag - OPEN_ROWS) {
               match travel::to_message(item.guild, item.channel, item.message) {
                  Ok(()) => {
                     if !item.done {
                        toggle_done(item.message);
                     }
                  },
                  Err(err) => {
                     app::note(&format!("opening a message: {}", err.name()));
                     screen::toast("Couldn't open that message");
                  },
               }
            }
         },
         _ => {},
      }
   }
}
