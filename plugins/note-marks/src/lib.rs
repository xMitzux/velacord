use std::{
   cell::{
      Cell as Counter,
      RefCell,
   },
   collections::BTreeMap,
};

use velacord::plugin::{
   discord::get,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      defer,
      sleep,
   },
   json::{
      Kind,
      Value,
   },
   lists::{
      Mark,
      Marked,
      Rules,
      SideList,
      abilities,
      rules_for,
   },
   log::{
      Level,
      write,
   },
};

const RELOAD_EVERY_MS: u32 = 600_000;
const RETRY_AFTER_MS: u32 = 30_000;
const PREVIEW_CHARS: usize = 20;
const NOTE_YELLOW: u32 = 0xFFF5_C26B;
const NOTE_UPDATE: &str = "USER_NOTE_UPDATE";
const MOST_MARKS: usize = 5_000;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "preview",
      title = "Show the start of the note",
      description = "Adds the first few words of your note after the note symbol",
      default = true
   )]
   preview: bool,
   #[setting(
      key = "directMessages",
      title = "Mark in the DM list",
      description = "Show the note symbol next to people in your DM list",
      default = true
   )]
   direct:  bool,
   #[setting(
      key = "members",
      title = "Mark in the member list",
      description = "Show the note symbol next to people in server member lists",
      default = true
   )]
   members: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Reload,
   NoteChanged,
}

struct Shelf {
   rules: Rules,
   list:  SideList,
   shown: Vec<(u64, String)>,
}

#[derive(Default)]
struct State {
   notes:   BTreeMap<u64, String>,
   preview: bool,
   direct:  bool,
   members: bool,
   shelves: Vec<Shelf>,
   hooks:   Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static ROUND: Counter<u64> = const { Counter::new(0) };
}

fn id_of(value: &Value) -> Option<u64> {
   value
      .text()
      .and_then(|text| text.trim().parse().ok())
      .or_else(|| value.unsigned())
}

fn read_notes(body: &Value) -> BTreeMap<u64, String> {
   match body.kind() {
      Kind::Object => {
         body
            .entries()
            .into_iter()
            .filter_map(|(user, note)| Some((user.trim().parse().ok()?, note.text()?)))
            .filter(|(_, note)| !note.trim().is_empty())
            .collect()
      },
      Kind::Array => {
         body
            .items()
            .iter()
            .filter_map(|entry| {
               let user = entry.get("note_user_id").or_else(|| entry.get("id"))?;
               Some((id_of(&user)?, entry.get("note")?.text()?))
            })
            .filter(|(_, note)| !note.trim().is_empty())
            .collect()
      },
      _ => BTreeMap::new(),
   }
}

async fn fetch_notes() -> Option<BTreeMap<u64, String>> {
   match get("/users/@me/notes".to_owned()).await {
      Ok(response) if (200..300).contains(&response.status) => {
         let Some(body) = Value::parse(&response.body) else {
            write(Level::Warn, "notes answer was not readable");
            return None;
         };
         Some(read_notes(&body))
      },
      Ok(response) => {
         write(Level::Warn, &format!("loading notes answered HTTP {}", response.status));
         None
      },
      Err(err) => {
         write(Level::Warn, &format!("loading notes: {err:?}"));
         None
      },
   }
}

fn preview_of(note: &str) -> String {
   let flat = note.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.chars().count() <= PREVIEW_CHARS {
      return format!("📝 {flat}");
   }
   let cut = flat.chars().take(PREVIEW_CHARS).collect::<String>();
   format!("📝 {}…", cut.trim_end())
}

fn publish() {
   STATE.with_borrow_mut(|state| {
      let full = state
         .notes
         .iter()
         .take(MOST_MARKS)
         .map(|(user, note)| {
            let text = if state.preview { preview_of(note) } else { "📝".to_owned() };
            (*user, text)
         })
         .collect::<Vec<_>>();
      for shelf in &mut state.shelves {
         let wanted = match shelf.list {
            SideList::DirectMessages if state.direct => full.clone(),
            SideList::Members if state.members => full.clone(),
            _ => Vec::new(),
         };
         if wanted == shelf.shown {
            continue;
         }
         let marks = wanted
            .iter()
            .map(|(user, text)| {
               Marked {
                  id:   *user,
                  mark: Mark {
                     text:  text.clone(),
                     color: Some(NOTE_YELLOW),
                  },
               }
            })
            .collect::<Vec<_>>();
         match shelf.rules.mark(&marks) {
            Ok(()) => shelf.shown = wanted,
            Err(err) => write(Level::Warn, &format!("showing notes: {}", err.name())),
         }
      }
   });
}

async fn reload() -> bool {
   let Some(notes) = fetch_notes().await else {
      return false;
   };
   STATE.with_borrow_mut(|state| state.notes = notes);
   publish();
   true
}

fn note_changed(payload: &Payload) {
   let json = payload.json();
   let Some(user) = json.get("id").as_ref().and_then(id_of) else {
      return;
   };
   let note = json.get("note").and_then(|note| note.text()).unwrap_or_default();
   STATE.with_borrow_mut(|state| {
      if note.trim().is_empty() {
         state.notes.remove(&user);
      } else {
         state.notes.insert(user, note);
      }
   });
   publish();
}

fn take_options(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.preview = options.preview;
      state.direct = options.direct;
      state.members = options.members;
   });
}

struct NoteMarks;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [gateway, discord_read],
   settings: Options,
   tags: Hook,
   description: "Shows a note symbol next to people you wrote a Discord note about, in your DM and member lists",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NoteMarks {
   async fn init() -> Result<(), String> {
      let shelves = [SideList::DirectMessages, SideList::Members]
         .into_iter()
         .filter(|list| abilities(*list).mark)
         .filter_map(|list| {
            rules_for(list)
               .inspect_err(|err| write(Level::Info, &format!("no list marks: {}", err.name())))
               .ok()
               .map(|rules| {
                  Shelf {
                     rules,
                     list,
                     shown: Vec::new(),
                  }
               })
         })
         .collect::<Vec<_>>();
      if shelves.is_empty() {
         write(Level::Info, "this Discord build cannot label the DM or member list");
         return Ok(());
      }
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = subscribe(Hook::NoteChanged.into(), NOTE_UPDATE, all)
         .inspect_err(|err| write(Level::Info, &format!("no {NOTE_UPDATE} events: {err:?}")))
         .ok()
         .into_iter()
         .collect();
      take_options(&Options::load());
      STATE.with_borrow_mut(|state| {
         state.shelves = shelves;
         state.hooks = hooks;
      });
      let round = ROUND.get() + 1;
      ROUND.set(round);
      defer(Hook::Reload.into(), round);
      Ok(())
   }

   async fn deferred(tag: Hook, id: u64) {
      if tag != Hook::Reload {
         return;
      }
      while ROUND.get() == id {
         let wait = if reload().await { RELOAD_EVERY_MS } else { RETRY_AFTER_MS };
         sleep(wait).await;
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      take_options(&options);
      publish();
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      if tag == Hook::NoteChanged {
         note_changed(payload);
      }
   }
}
