mod clock;
mod names;
use std::{
   cell::RefCell,
   collections::BTreeMap,
};

use velacord_sdk::{
   Icon,
   Spot,
   Tree,
   app,
   build,
   commands::{
      self,
      Call,
      Command,
      Form,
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
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
   },
   store,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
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

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "listMark",
      title = "Mark channels that have a note",
      about = "Shows the word note next to those channels in the channel list",
      usual = true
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
   _mounted: Shown,
}

#[derive(Default)]
struct State {
   notes:   BTreeMap<u64, Note>,
   menus:   Vec<Entry>,
   command: Option<Command>,
   rules:   Option<RuleSet>,
   editing: Option<Editing>,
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
   let Some(saved) = store::load::<Tree>(KEY) else {
      return BTreeMap::new();
   };
   saved
      .entries()
      .into_iter()
      .filter_map(|(id, note)| {
         Some((id.parse().ok()?, Note {
            text:   note.text("text")?,
            at:     note.id("at").unwrap_or(0),
            server: note.truth("server").unwrap_or(false),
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
   match store::write(KEY, &format!("{{{body}}}")) {
      Ok(()) => true,
      Err(err) => {
         app::warn(&format!("{PLUGIN}: saving: {err:?}"));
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
         rules.reset();
         return;
      }
      let marks = state
         .notes
         .iter()
         .filter(|(_, note)| !note.server)
         .map(|(id, _)| {
            Label {
               about: *id,
               text:  "note".to_owned(),
               color: Some(NOTE_MARK_COLOR),
            }
         })
         .collect::<Vec<_>>();
      if marks.is_empty() {
         rules.reset();
      } else if let Err(err) = rules.label(&marks) {
         app::note(&format!("{PLUGIN}: marking channels: {}", err.name()));
      }
   });
}

fn menu(label: &str) -> Row {
   Row {
      face:       Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Named("Pencil".to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: false,
      children:   Vec::new(),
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
      Some(note) if note.at > 0 => {
         format!(
            "Only you can see this. Last changed {}",
            clock::short(note.at)
         )
      },
      _ => "Only you can see this. It stays on this device".to_owned(),
   };
   let subtitle = match place {
      Some(place) => format!("{place} \u{b7} {detail}"),
      None => detail,
   };
   let draft = existing.map(|note| note.text).unwrap_or_default();
   STATE.with_borrow_mut(|state| state.editing = None);
   let built = (|| {
      let root = build::column(DIALOG_ROOT, Gap::Medium)?;
      let field = build::field(FIELD, &draft, "Rules, reminders, who to ask…", true)?;
      root.put(&field, None);
      build::add(
         &root,
         build::text(
            &format!("Up to {LONGEST_NOTE} characters"),
            Lettering::Quiet,
         ),
      );
      let footer = build::row(0, Gap::Small)?;
      build::add(&footer, build::button(CANCEL, "Cancel", ButtonLook::Second));
      if !draft.is_empty() {
         build::add(
            &footer,
            build::button(DELETE, "Delete note", ButtonLook::Danger),
         );
      }
      build::add(&footer, build::button(SAVE, "Save note", ButtonLook::Main));
      Some((root, field, footer))
   })();
   let Some((root, field, footer)) = built else {
      screen::toast("The note could not be opened");
      return;
   };
   match screen::open_dialog(
      &Dialog {
         title:    title.to_owned(),
         subtitle: Some(subtitle),
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   ) {
      Ok(mounted) => {
         STATE.with_borrow_mut(|state| {
            state.editing = Some(Editing {
               id,
               server,
               draft,
               _nodes: vec![root, field, footer],
               _mounted: mounted,
            });
         })
      },
      Err(err) => {
         app::warn(&format!("{PLUGIN}: dialog: {}", err.name()));
         screen::toast("The note could not be opened");
      },
   }
}

fn store(id: u64, server: bool, text: &str) {
   let text = text.trim();
   let text = text.chars().take(LONGEST_NOTE).collect::<String>();
   let outcome = STATE.with_borrow_mut(|state| {
      if text.is_empty() {
         let had = state.notes.remove(&id).is_some();
         return (
            save(&state.notes),
            if had {
               "Note deleted"
            } else {
               "Nothing to save"
            },
         );
      }
      if !state.notes.contains_key(&id) && state.notes.len() >= MOST_NOTES {
         return (true, "You have reached 500 notes. Delete an old one first");
      }
      state.notes.insert(id, Note {
         text,
         at: app::clock(),
         server,
      });
      (save(&state.notes), "Note saved")
   });
   STATE.with_borrow_mut(|state| state.editing = None);
   if outcome.0 {
      screen::toast(outcome.1);
   } else {
      screen::toast("Couldn't save the note");
   }
   refresh_marks();
}

struct ChannelNotes;

#[velacord_sdk::plugin(
   options: Options,
   description: "Lets you keep a private note for any channel or server, opened from its menu or with /channelnote",
   version: "1.0.4",
   author: "Velacord",
   warning: "Saves your notes, with the ID of each channel or server, on this PC",
   enabled: false,
)]
impl Plugin for ChannelNotes {
   async fn start() -> Result<(), String> {
      let mut menus = Vec::new();
      match menus::add(CHANNEL_MENU, On::Channel, &menu("Channel note")) {
         Ok(action) => menus.push(action),
         Err(err) => app::note(&format!("{PLUGIN}: no channel menu: {}", err.name())),
      }
      match menus::add(SERVER_MENU, On::Guild, &menu("Server note")) {
         Ok(action) => menus.push(action),
         Err(err) => app::note(&format!("{PLUGIN}: no server menu: {}", err.name())),
      }
      let command = commands::add(
         COMMAND,
         "channelnote",
         "Open your private note for this channel",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("{PLUGIN}: no command: {}", err.name())))
      .ok();
      let rules = if lists::powers(Which::Channels).mark {
         lists::rules(Which::Channels).ok()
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

   async fn row_chosen(tag: u32, _child: Option<u32>, _target: On, id: u64) {
      open_editor(id, tag == SERVER_MENU).await;
   }

   async fn run(_tag: u32, Call { spot: place, .. }: Call) -> commands::Answer {
      match place.channel {
         Some(channel) => open_editor(channel, false).await,
         None => screen::toast("Open a channel first"),
      }
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      let editing = STATE.with_borrow(|state| {
         state
            .editing
            .as_ref()
            .map(|editing| (editing.id, editing.server, editing.draft.clone()))
      });
      let Some((id, server, draft)) = editing else {
         return;
      };
      match (tag, event) {
         (FIELD, Touch::Typed(text)) => {
            STATE.with_borrow_mut(|state| {
               if let Some(editing) = state.editing.as_mut() {
                  editing.draft = text;
               }
            })
         },
         (SAVE, Touch::Pressed) => store(id, server, &draft),
         (DELETE, Touch::Pressed) => store(id, server, ""),
         (CANCEL, Touch::Pressed) => {
            STATE.with_borrow_mut(|state| state.editing = None);
            screen::toast("Nothing changed");
         },
         (_, Touch::Closed) => STATE.with_borrow_mut(|state| state.editing = None),
         _ => {},
      }
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      refresh_marks();
   }
}
