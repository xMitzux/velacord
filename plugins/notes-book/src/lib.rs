mod rest;
mod shared;
use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   build,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   screen::{
      self,
      Shown,
   },
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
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
   _mounted: Shown,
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
   let card = build::card(None, None)?;
   let head = build::row(0, Gap::Small)?;
   build::add(&head, build::text(&note.name, Lettering::Label));
   build::add(&head, build::button(ROWS + index, "Copy", ButtonLook::Bare));
   card.put(&head, None);
   build::add(&card, build::text(&note.text, Lettering::Normal));
   Some(card)
}

fn build_list(page: &mut Page) -> Option<Node> {
   let list = build::column(0, Gap::Small)?;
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
      build::add(&list, build::text(empty, Lettering::Quiet));
   }
   for (index, note) in (0u32..).zip(found.iter().take(LIST_CAP)) {
      page.shown.push(note.text.clone());
      build::add(&list, note_node(note, index));
   }
   if found.len() > LIST_CAP {
      build::add(
         &list,
         build::text(&more_line(found.len() - LIST_CAP), Lettering::Quiet),
      );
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
         page.holder.take(&old);
      }
      page.holder.put(&list, None);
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
      let Some(text) = value.as_text().filter(|text| !text.trim().is_empty()) else {
         continue;
      };
      let name = user_name(user)
         .await
         .unwrap_or_else(|| format!("User {user}"));
      notes.push(Note { user, name, text });
   }
   notes.sort_by_key(|note| note.name.to_lowercase());
   Ok(notes)
}

async fn open_notes() {
   screen::toast("Loading your notes");
   let notes = match load_notes().await {
      Ok(notes) => notes,
      Err(reason) => {
         screen::toast(&reason);
         return;
      },
   };
   PAGE.set(None);
   let opened = (|| {
      let root = build::column(PAGE_ROOT, Gap::Medium)?;
      build::add(
         &root,
         build::text(
            &format!(
               "{} \u{b7} Read only. Edit a note from the person's profile.",
               plural(notes.len(), "note", "notes")
            ),
            Lettering::Quiet,
         ),
      );
      let tools = build::row(0, Gap::Small)?;
      build::add(&tools, build::search(SEARCH, "", "Search names and notes"));
      build::add(
         &tools,
         build::button(COPY_ALL, "Copy all notes", ButtonLook::Second),
      );
      root.put(&tools, None);
      let holder = build::scroll()?;
      root.put(&holder, None);
      let mounted = screen::open_page("Your notes", &root).ok()?;
      let mut page = Page {
         _mounted: mounted,
         holder,
         list: None,
         notes,
         query: String::new(),
         shown: Vec::new(),
      };
      let list = build_list(&mut page)?;
      page.holder.put(&list, None);
      page.list = Some(list);
      Some(page)
   })();
   match opened {
      Some(page) => PAGE.set(Some(page)),
      None => screen::toast("Couldn't open your notes"),
   }
}

fn copy_all() {
   let (count, text) = PAGE.with_borrow(|page| {
      page.as_ref().map_or((0, String::new()), |page| {
         (
            page.notes.len(),
            page
               .notes
               .iter()
               .map(Note::block)
               .collect::<Vec<_>>()
               .join("\n\n"),
         )
      })
   });
   if count == 0 {
      screen::toast("There are no notes to copy");
      return;
   }
   screen::copy(&text);
   screen::toast(&format!("Copied {}", plural(count, "note", "notes")));
}

struct NotesBook;

#[velacord_sdk::plugin(
   description: "Adds a /notes command that shows every note you wrote about people in one searchable list",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for NotesBook {
   async fn start() -> Result<(), String> {
      let command = commands::add(
         COMMAND,
         "notes",
         "Show all the notes you wrote about people",
         None,
         &Form::Words,
      )
      .map_err(|err| format!("no /notes: {}", err.name()))?;
      REGISTERED.set(Some(command));
      Ok(())
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open_notes().await;
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (PAGE_ROOT, Touch::Closed) => PAGE.set(None),
         (SEARCH, Touch::Typed(text) | Touch::Entered(text)) => {
            PAGE.with_borrow_mut(|page| {
               if let Some(page) = page.as_mut() {
                  page.query = text;
               }
            });
            redraw();
         },
         (COPY_ALL, Touch::Pressed) => copy_all(),
         (tag, Touch::Pressed) if tag >= ROWS => {
            let note = PAGE.with_borrow(|page| {
               page
                  .as_ref()?
                  .shown
                  .get(usize::try_from(tag - ROWS).ok()?)
                  .cloned()
            });
            if let Some(note) = note {
               screen::copy(&note);
               screen::toast("Note copied");
            }
         },
         _ => {},
      }
   }
}
