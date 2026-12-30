use std::collections::BTreeMap;

use velacord_sdk::{
   FromJson,
   Hold,
   Spot,
   ToJson,
   app,
   build,
   clock,
   commands,
   commands::{
      Call,
      Slash,
   },
   lists,
   lists::{
      Label,
      RuleSet,
      Which,
   },
   menus,
   menus::{
      On,
      Row,
   },
   names,
   screen,
   screen::{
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

velacord_sdk::options! {
   list_mark = switch(on),
      "Mark channels that have a note",
      "Shows the word note next to those channels in the channel list";
}

#[derive(Clone, FromJson, ToJson)]
struct Note {
   text:   String,
   #[json(usual)]
   at:     u64,
   #[json(usual)]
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
   rules:   Option<RuleSet>,
   editing: Option<Editing>,
}

velacord_sdk::memory! {
   STATE: State;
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
   Row::new(label, "Pencil")
}

async fn show_editor(id: u64, server: bool) {
   let existing = STATE.with_borrow(|state| state.notes.get(&id).cloned());
   let (title, place) = if server {
      ("Server note", names::server(id).await)
   } else {
      ("Channel note", names::hashed(id).await)
   };
   let detail = match &existing {
      Some(note) if note.at > 0 => {
         format!(
            "Only you can see this. Last changed {}",
            clock::long_recent(note.at)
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
            store::keep(KEY, &state.notes),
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
      (store::keep(KEY, &state.notes), "Note saved")
   });
   STATE.with_borrow_mut(|state| state.editing = None);
   if outcome.0 {
      screen::toast(outcome.1);
   } else {
      screen::toast("Your note wasn't saved");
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
      menus::add(CHANNEL_MENU, On::Channel, &menu("Channel note"))
         .offer("the menu of channels is missing");
      menus::add(SERVER_MENU, On::Guild, &menu("Server note"))
         .offer("the menu of servers is missing");
      Slash::new("channelnote", "Open your private note for this channel").offer(COMMAND);
      let rules = if lists::powers(Which::Channels).mark {
         lists::rules(Which::Channels).ok()
      } else {
         None
      };
      let notes = store::load(KEY).unwrap_or_default();
      STATE.with_borrow_mut(|state| {
         state.rules = rules;
         state.notes = notes;
      });
      refresh_marks();
      Ok(())
   }

   async fn row_chosen(tag: u32, _child: Option<u32>, _target: On, id: u64) {
      show_editor(id, tag == SERVER_MENU).await;
   }

   async fn run(_tag: u32, Call { spot: place, .. }: Call) -> commands::Answer {
      match place.channel {
         Some(channel) => show_editor(channel, false).await,
         None => screen::toast("Go to a channel before you do this"),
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
