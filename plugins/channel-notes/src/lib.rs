mod clock;
mod kit;
mod names;

use std::{
   cell::RefCell,
   collections::BTreeMap,
};

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   host::now,
   json::Value,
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
   storage,
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      ButtonStyle,
      Choice,
      Dialog,
      DialogSize,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Space,
      TextStyle,
      add_menu_action,
      open_dialog,
      toast,
   },
};

const PLUGIN: &str = "channel-notes";
const KEY: &str = "notes";
const CHANNEL_MENU: u32 = 1;
const SERVER_MENU: u32 = 2;
const COMMAND: u32 = 3;
const FIELD: u32 = 4;
const SAVE: u32 = 5;
const DELETE: u32 = 6;
const CANCEL: u32 = 7;
const DIALOG_ROOT: u32 = 8;
const MOST_NOTES: usize = 500;
const LONGEST_NOTE: usize = 4000;
const NOTE_MARK_COLOR: u32 = 0xFFF0_B232;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "listMark",
      title = "Mark channels that have a note",
      description = "Shows the word note next to those channels in the channel list",
      default = true
   )]
   list_mark: bool,
}

#[derive(Clone)]
struct Note {
   text:   String,
   at:     u64,
   server: bool,
}

struct Editing {
   id:       u64,
   server:   bool,
   draft:    String,
   _nodes:   Vec<Node>,
   _mounted: Mounted,
}

#[derive(Default)]
struct State {
   notes:    BTreeMap<u64, Note>,
   menus:    Vec<Action>,
   command:  Option<Command>,
   rules:    Option<Rules>,
   editing:  Option<Editing>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn quoted(text: &str) -> String {
   let mut out = String::from("\"");
   let mut rest = text;
   while let Some(at) = rest.find(|letter: char| letter < ' ' || matches!(letter, '"' | '\\')) {
      let (plain, special) = rest.split_at(at);
      out += plain;
      out += &match special.as_bytes()[0] {
         byte @ (b'"' | b'\\') => format!("\\{}", char::from(byte)),
         b'\n' => "\\n".to_owned(),
         b'\t' => "\\t".to_owned(),
         b'\r' => String::new(),
         _ => " ".to_owned(),
      };
      rest = &special[1..];
   }
   out + rest + "\""
}

fn load() -> BTreeMap<u64, Note> {
   let Some(saved) = storage::get(KEY).and_then(|text| Value::parse(&text)) else {
      return BTreeMap::new();
   };
   saved
      .entries()
      .into_iter()
      .filter_map(|(id, note)| {
         Some((id.parse().ok()?, Note {
            text:   note.get("text")?.text()?,
            at:     note.get("at").and_then(|at| at.unsigned()).unwrap_or(0),
            server: note.get("server").and_then(|server| server.boolean()).unwrap_or(false),
         }))
      })
      .collect()
}

fn save(notes: &BTreeMap<u64, Note>) -> bool {
   let body = notes
      .iter()
      .map(|(id, note)| {
         format!(
            "\"{id}\":{{\"text\":{},\"at\":{},\"server\":{}}}",
            quoted(&note.text),
            note.at,
            note.server
         )
      })
      .collect::<Vec<_>>()
      .join(",");
   match storage::set(KEY, &format!("{{{body}}}")) {
      Ok(()) => true,
      Err(err) => {
         write(Level::Warn, &format!("{PLUGIN}: saving: {err:?}"));
         false
      },
   }
}

fn refresh_marks() {
   let wanted = Options::load().list_mark;
   STATE.with_borrow(|state| {
      let Some(rules) = state.rules.as_ref() else {
         return;
      };
      if !wanted {
         rules.clear();
         return;
      }
      let marks = state
         .notes
         .iter()
         .filter(|(_, note)| !note.server)
         .map(|(id, _)| Marked {
            id:   *id,
            mark: Mark {
               text:  "note".to_owned(),
               color: Some(NOTE_MARK_COLOR),
            },
         })
         .collect::<Vec<_>>();
      if marks.is_empty() {
         rules.clear();
      } else if let Err(err) = rules.mark(&marks) {
         write(Level::Info, &format!("{PLUGIN}: marking channels: {}", err.name()));
      }
   });
}

fn menu(label: &str) -> MenuAction {
   MenuAction {
      row:         Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Mana("Pencil".to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: false,
      children:    Vec::new(),
   }
}

async fn open_editor(id: u64, server: bool) {
   let existing = STATE.with_borrow(|state| state.notes.get(&id).cloned());
   let (title, place) = if server {
      ("Server note", names::guild_name(PLUGIN, id).await)
   } else {
      ("Channel note", names::channel_name(PLUGIN, id).await)
   };
   let detail = match &existing {
      Some(note) if note.at > 0 => format!("Only you can see this. Last changed {}", clock::short(note.at)),
      _ => "Only you can see this. It stays on this device".to_owned(),
   };
   let subtitle = match place {
      Some(place) => format!("{place} \u{b7} {detail}"),
      None => detail,
   };
   let draft = existing.map(|note| note.text).unwrap_or_default();
   STATE.with_borrow_mut(|state| state.editing = None);
   let built = (|| {
      let root = kit::column(DIALOG_ROOT, Space::Md)?;
      let field = kit::field(FIELD, &draft, "Rules, reminders, who to ask…", true)?;
      root.insert(&field, None);
      kit::add(
         &root,
         kit::text(&format!("Up to {LONGEST_NOTE} characters"), TextStyle::Muted),
      );
      let footer = kit::row(0, Space::Sm)?;
      kit::add(&footer, kit::button(CANCEL, "Cancel", ButtonStyle::Secondary));
      if !draft.is_empty() {
         kit::add(&footer, kit::button(DELETE, "Delete note", ButtonStyle::Danger));
      }
      kit::add(&footer, kit::button(SAVE, "Save note", ButtonStyle::Primary));
      Some((root, field, footer))
   })();
   let Some((root, field, footer)) = built else {
      toast("The note could not be opened");
      return;
   };
   match open_dialog(
      &Dialog {
         title: title.to_owned(),
         subtitle: Some(subtitle),
         size: DialogSize::Medium,
      },
      &root,
      Some(&footer),
   ) {
      Ok(mounted) => STATE.with_borrow_mut(|state| {
         state.editing = Some(Editing {
            id,
            server,
            draft,
            _nodes: vec![root, field, footer],
            _mounted: mounted,
         });
      }),
      Err(err) => {
         write(Level::Warn, &format!("{PLUGIN}: dialog: {}", err.name()));
         toast("The note could not be opened");
      },
   }
}

fn store(id: u64, server: bool, text: &str) {
   let text = text.trim();
   let text = text.chars().take(LONGEST_NOTE).collect::<String>();
   let outcome = STATE.with_borrow_mut(|state| {
      if text.is_empty() {
         let had = state.notes.remove(&id).is_some();
         return (save(&state.notes), if had { "Note deleted" } else { "Nothing to save" });
      }
      if !state.notes.contains_key(&id) && state.notes.len() >= MOST_NOTES {
         return (true, "You have reached 500 notes. Delete an old one first");
      }
      state.notes.insert(id, Note {
         text,
         at: now(),
         server,
      });
      (save(&state.notes), "Note saved")
   });
   STATE.with_borrow_mut(|state| state.editing = None);
   if outcome.0 {
      toast(outcome.1);
   } else {
      toast("Couldn't save the note");
   }
   refresh_marks();
}

struct ChannelNotes;

#[velacord_sdk::plugin(
   grants: [gateway],
   settings: Options,
   description: "Lets you keep a private note for any channel or server, opened from its menu or with /channelnote",
   version: "1.0.4",
   author: "Velacord",
   warning: "Saves your notes, with the ID of each channel or server, on this PC",
   enabled: false,
)]
impl Plugin for ChannelNotes {
   async fn init() -> Result<(), String> {
      let mut menus = Vec::new();
      match add_menu_action(CHANNEL_MENU, MenuTarget::Channel, &menu("Channel note")) {
         Ok(action) => menus.push(action),
         Err(err) => write(Level::Info, &format!("{PLUGIN}: no channel menu: {}", err.name())),
      }
      match add_menu_action(SERVER_MENU, MenuTarget::Guild, &menu("Server note")) {
         Ok(action) => menus.push(action),
         Err(err) => write(Level::Info, &format!("{PLUGIN}: no server menu: {}", err.name())),
      }
      let command = register(COMMAND, "channelnote", "Open your private note for this channel", None)
         .inspect_err(|err| write(Level::Info, &format!("{PLUGIN}: no command: {}", err.name())))
         .ok();
      let rules = if abilities(SideList::Channels).mark {
         rules_for(SideList::Channels).ok()
      } else {
         None
      };
      let notes = load();
      STATE.with_borrow_mut(|state| {
         state.menus = menus;
         state.command = command;
         state.rules = rules;
         state.notes = notes;
      });
      refresh_marks();
      Ok(())
   }

   async fn menu_action(tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      open_editor(id, tag == SERVER_MENU).await;
   }

   async fn command(_tag: u32, _args: String, place: Place) -> Outcome {
      match place.channel {
         Some(channel) => open_editor(channel, false).await,
         None => toast("Open a channel first"),
      }
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      let editing = STATE.with_borrow(|state| {
         state.editing.as_ref().map(|editing| (editing.id, editing.server, editing.draft.clone()))
      });
      let Some((id, server, draft)) = editing else {
         return;
      };
      match (tag, event) {
         (FIELD, Event::Input(text)) => STATE.with_borrow_mut(|state| {
            if let Some(editing) = state.editing.as_mut() {
               editing.draft = text;
            }
         }),
         (SAVE, Event::Press) => store(id, server, &draft),
         (DELETE, Event::Press) => store(id, server, ""),
         (CANCEL, Event::Press) => {
            STATE.with_borrow_mut(|state| state.editing = None);
            toast("Nothing changed");
         },
         (_, Event::Dismissed) => STATE.with_borrow_mut(|state| state.editing = None),
         _ => {},
      }
   }

   async fn setting_changed(_key: OptionsKey, _options: Options) {
      refresh_marks();
   }
}
