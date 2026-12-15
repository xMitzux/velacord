mod kit;
mod rest;
mod shared;

use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   types::Place,
   ui::{
      ButtonStyle,
      Mounted,
      Node,
      Space,
      TextStyle,
      copy,
      open_page,
      toast,
   },
};

use crate::{
   rest::fetch,
   shared::{
      LIST_CAP,
      more_line,
      plural,
      user_name,
   },
};

const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 10;
const SEARCH: u32 = 11;
const COPY_ALL: u32 = 12;
const ROWS: u32 = 1000;

#[derive(Clone)]
struct Note {
   user: u64,
   name: String,
   text: String,
}

impl Note {
   fn block(&self) -> String {
      format!("{} ({})\n{}", self.name, self.user, self.text)
   }
}

struct Page {
   _mounted: Mounted,
   holder:   Node,
   list:     Option<Node>,
   notes:    Vec<Note>,
   query:    String,
   shown:    Vec<String>,
}

thread_local! {
   static REGISTERED: RefCell<Option<Command>> = const { RefCell::new(None) };
   static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

fn note_node(note: &Note, index: u32) -> Option<Node> {
   let card = kit::card(None, None)?;
   let head = kit::row(0, Space::Sm)?;
   kit::add(&head, kit::text(&note.name, TextStyle::Label));
   kit::add(&head, kit::button(ROWS + index, "Copy", ButtonStyle::Ghost));
   card.insert(&head, None);
   kit::add(&card, kit::text(&note.text, TextStyle::Body));
   Some(card)
}

fn build_list(page: &mut Page) -> Option<Node> {
   let list = kit::column(0, Space::Sm)?;
   let query = page.query.trim().to_lowercase();
   let found = page
      .notes
      .iter()
      .filter(|note| {
         query.is_empty()
            || note.name.to_lowercase().contains(&query)
            || note.text.to_lowercase().contains(&query)
            || note.user.to_string().contains(&query)
      })
      .collect::<Vec<_>>();
   page.shown.clear();
   if found.is_empty() {
      let empty = if page.notes.is_empty() {
         "You haven't written any notes about people yet."
      } else {
         "No note matches your search."
      };
      kit::add(&list, kit::text(empty, TextStyle::Muted));
   }
   for (index, note) in (0u32..).zip(found.iter().take(LIST_CAP)) {
      page.shown.push(note.text.clone());
      kit::add(&list, note_node(note, index));
   }
   if found.len() > LIST_CAP {
      kit::add(&list, kit::text(&more_line(found.len() - LIST_CAP), TextStyle::Muted));
   }
   Some(list)
}

fn redraw() {
   PAGE.with_borrow_mut(|page| {
      let Some(page) = page.as_mut() else {
         return;
      };
      let Some(list) = build_list(page) else {
         return;
      };
      if let Some(old) = page.list.take() {
         page.holder.remove(&old);
      }
      page.holder.insert(&list, None);
      page.list = Some(list);
   });
}

async fn load_notes() -> Result<Vec<Note>, String> {
   let found = fetch("/users/@me/notes", "your notes").await?;
   let mut notes = Vec::new();
   for (key, value) in found.entries() {
      let Ok(user) = key.parse::<u64>() else {
         continue;
      };
      let Some(text) = value.text().filter(|text| !text.trim().is_empty()) else {
         continue;
      };
      let name = user_name(user).await.unwrap_or_else(|| format!("User {user}"));
      notes.push(Note {
         user,
         name,
         text,
      });
   }
   notes.sort_by_key(|note| note.name.to_lowercase());
   Ok(notes)
}

async fn open_notes() {
   toast("Loading your notes");
   let notes = match load_notes().await {
      Ok(notes) => notes,
      Err(reason) => {
         toast(&reason);
         return;
      },
   };
   PAGE.set(None);
   let opened = (|| {
      let root = kit::column(PAGE_ROOT, Space::Md)?;
      kit::add(
         &root,
         kit::text(
            &format!(
               "{} \u{b7} Read only. Edit a note from the person's profile.",
               plural(notes.len(), "note", "notes")
            ),
            TextStyle::Muted,
         ),
      );
      let tools = kit::row(0, Space::Sm)?;
      kit::add(&tools, kit::search(SEARCH, "", "Search names and notes"));
      kit::add(&tools, kit::button(COPY_ALL, "Copy all notes", ButtonStyle::Secondary));
      root.insert(&tools, None);
      let holder = kit::scroll()?;
      root.insert(&holder, None);
      let mounted = open_page("Your notes", &root).ok()?;
      let mut page = Page {
         _mounted: mounted,
         holder,
         list: None,
         notes,
         query: String::new(),
         shown: Vec::new(),
      };
      let list = build_list(&mut page)?;
      page.holder.insert(&list, None);
      page.list = Some(list);
      Some(page)
   })();
   match opened {
      Some(page) => PAGE.set(Some(page)),
      None => toast("Couldn't open your notes"),
   }
}

fn copy_all() {
   let (count, text) = PAGE.with_borrow(|page| {
      page.as_ref().map_or((0, String::new()), |page| {
         (
            page.notes.len(),
            page.notes.iter().map(Note::block).collect::<Vec<_>>().join("\n\n"),
         )
      })
   });
   if count == 0 {
      toast("There are no notes to copy");
      return;
   }
   copy(&text);
   toast(&format!("Copied {}", plural(count, "note", "notes")));
}

struct NotesBook;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read],
   description: "Adds a /notes command that shows every note you wrote about people in one searchable list",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for NotesBook {
   async fn init() -> Result<(), String> {
      let command = register(COMMAND, "notes", "Show all the notes you wrote about people", None)
         .map_err(|err| format!("no /notes: {}", err.name()))?;
      REGISTERED.set(Some(command));
      Ok(())
   }

   async fn command(_tag: u32, _args: String, _place: Place) -> Outcome {
      open_notes().await;
      Outcome::None
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (PAGE_ROOT, Event::Dismissed) => PAGE.set(None),
         (SEARCH, Event::Input(text) | Event::Submit(text)) => {
            PAGE.with_borrow_mut(|page| {
               if let Some(page) = page.as_mut() {
                  page.query = text;
               }
            });
            redraw();
         },
         (COPY_ALL, Event::Press) => copy_all(),
         (tag, Event::Press) if tag >= ROWS => {
            let note = PAGE.with_borrow(|page| {
               page
                  .as_ref()?
                  .shown
                  .get(usize::try_from(tag - ROWS).ok()?)
                  .cloned()
            });
            if let Some(note) = note {
               copy(&note);
               toast("Note copied");
            }
         },
         _ => {},
      }
   }
}
