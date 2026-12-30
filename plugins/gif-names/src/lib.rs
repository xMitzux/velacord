mod browser;
mod found;
mod library;
mod names;
mod naming;
mod parts;

use browser::{
   Browser,
   Task,
};
use library::{
   Library,
   NamedGif,
};
use naming::Naming;
use velacord_sdk::{
   Hold,
   Message,
   Spot,
   Trouble,
   Verdict,
   app,
   chat,
   chat::Completion,
   commands,
   commands::{
      Call,
      Field,
      Given,
      Hint,
      Slash,
   },
   menus,
   menus::{
      Choice,
      Gif,
      Menu,
      Row,
   },
   screen,
   typing,
   typing::Moment,
   view::Touch,
};

const SENDING: u32 = 1;
const ROW_ON_MESSAGE: u32 = 2;
const PICKER_ROW: u32 = 3;
const SEND_NAMED: u32 = 4;
const SHOW_LIBRARY: u32 = 5;
const NAME_PARAMETER: &str = "name";
const MOST_COMPLETIONS: usize = 1024;
const MOST_SUGGESTIONS: usize = 25;

velacord_sdk::options! {
   replace = switch(on),
      "Send a GIF by its name",
      "A name between colons, like :jolly:, is sent as the GIF you gave that name";

   library = button,
      "GIF library",
      "Look through the GIFs you named, rename or delete them";
}

enum Window {
   Naming(Naming),
   Library(Browser),
}

struct State {
   library:     Library,
   window:      Option<Window>,
   completions: Option<chat::Watch>,
}

velacord_sdk::memory! {
   STATE: State = const { State {
         library:     Library::empty(),
         window:      None,
         completions: None,
      } };
}

fn note(what: &str, err: Trouble) {
   app::warn(&format!("gif-names: {what}: {}", err.name()));
}

fn entry() -> Choice {
   Choice::new("Give This GIF a Name").icon("Gif")
}

impl State {
   fn offer_names(&mut self) {
      self.completions = None;
      let rows = self
         .library
         .all()
         .iter()
         .take(MOST_COMPLETIONS)
         .map(|gif| {
            Completion {
               name:   gif.name.clone(),
               writes: format!(":{}:", gif.name),
            }
         })
         .collect::<Vec<_>>();
      if rows.is_empty() || !Options::load().replace {
         return;
      }
      match chat::complete(&rows) {
         Ok(completions) => self.completions = Some(completions),
         Err(err) => {
            app::note(&format!(
               "gif-names: names are not offered while typing: {}",
               err.name()
            ));
         },
      }
   }

   fn show_naming(&mut self, gif: NamedGif, library_at: Option<String>) {
      self.window = None;
      match Naming::open(gif, &self.library, library_at) {
         Ok(naming) => self.window = Some(Window::Naming(naming)),
         Err(err) => {
            note("the window for the name did not open", err);
            screen::toast("Couldn't open the window for the name");
         },
      }
   }

   fn show_library(&mut self, search: String) {
      self.window = None;
      match Browser::open(&self.library, search) {
         Ok(browser) => self.window = Some(Window::Library(browser)),
         Err(err) => {
            note("the GIFs with names didn't open", err);
            screen::toast("Couldn't open your GIF library");
         },
      }
   }

   fn name_of_type(&mut self, typed: String) {
      if let Some(Window::Naming(naming)) = &mut self.window
         && let Err(err) = naming.name_of_type(typed, &self.library)
      {
         note("the window for the name was not updated", err);
      }
   }

   fn save_name(&mut self) {
      let Some(Window::Naming(naming)) = &self.window else {
         return;
      };
      match naming.save(&mut self.library) {
         Ok(name) => {
            let library_at = naming.library_at.clone();
            self.window = None;
            self.offer_names();
            screen::toast(&format!("The name is now :{name}:"));
            if let Some(search) = library_at {
               self.show_library(search);
            }
         },
         Err(reason) => screen::toast(&reason),
      }
   }

   fn search(&mut self, search: String) {
      if let Some(Window::Library(browser)) = &mut self.window {
         browser.search = search;
         self.refresh_library();
      }
   }

   fn refresh_library(&mut self) {
      if let Some(Window::Library(browser)) = &mut self.window
         && let Err(err) = browser.refresh(&self.library)
      {
         note("the library was not updated", err);
      }
   }

   fn run(&mut self, tag: u32) {
      let Some(Window::Library(browser)) = &self.window else {
         return;
      };
      let Some((task, gif)) = browser.pressed(tag) else {
         return;
      };
      match task {
         Task::Insert => self.insert(&gif),
         Task::CopyLink => {
            screen::copy(&gif.url);
            screen::toast("Copied link");
         },
         Task::Rename => {
            let search = browser.search.clone();
            self.show_naming(gif, Some(search));
         },
         Task::Delete => {
            match self.library.delete(&gif.name) {
               Ok(()) => screen::toast(&format!("Deleted :{}:", gif.name)),
               Err(reason) => screen::toast(reason),
            }
            self.offer_names();
            self.refresh_library();
         },
      }
   }

   fn insert(&mut self, gif: &NamedGif) {
      match screen::write(&format!("{} ", gif.url)) {
         Ok(()) => self.window = None,
         Err(err) => {
            note("the GIF was not put in the message box", err);
            screen::toast("Couldn't put the GIF in the message box. Open a chat first");
         },
      }
   }

   fn closed(&mut self, tag: u32) {
      let is_open = matches!(
         (&self.window, tag),
         (Some(Window::Naming(_)), naming::WINDOW) | (Some(Window::Library(_)), browser::WINDOW)
      );
      if is_open {
         self.window = None;
      }
   }
}

fn declare_commands() {
   Slash::new("namedgif", "Send a GIF you gave a name")
      .icon("Gif")
      .asks([Field::text(NAME_PARAMETER, "The name of the GIF")
         .needed()
         .hinted()])
      .offer(SEND_NAMED);
   Slash::new("gifs", "Open your library of named GIFs")
      .icon("Gif")
      .offer(SHOW_LIBRARY);
}

fn name_given(arguments: &[(String, Given)]) -> String {
   arguments
      .iter()
      .find_map(|argument| {
         match &argument.1 {
            commands::Given::Text(typed) if argument.0 == NAME_PARAMETER => {
               Some(names::tidy(typed))
            },
            _ => None,
         }
      })
      .unwrap_or_default()
}

struct GifNames;

#[velacord_sdk::plugin(
   options: Options,
   web: true,
   description: "Lets you give GIFs a name and send them by writing :name:, with a library to look them up",
   warning: "Naming a GIF or opening the library can load the GIFs straight from the site they are on, like Tenor or Giphy. Saves the names you give with the GIF links on this PC",
   version: "1.1.4",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for GifNames {
   async fn start() -> Result<(), String> {
      let library = Library::load()
         .ok_or("Your named GIFs can only be read in part, so nothing is changed in the file")?;
      menus::add(ROW_ON_MESSAGE, Menu::Message, &Row::of(entry()).asking())
         .offer("no row in the menu of messages");
      menus::add(PICKER_ROW, Menu::Gif, &Row::of(entry())).offer("no row in the GIF picker here");
      typing::follow(SENDING, Moment::Send).hold()?;
      declare_commands();
      STATE.with_borrow_mut(|state| {
         state.library = library;
         state.offer_names();
      });
      Ok(())
   }

   fn before_send(_tag: u32, text: String, _place: Spot) -> Verdict {
      if !Options::load().replace {
         return Verdict::Keep;
      }
      let changed = STATE.with_borrow(|state| {
         names::with_links(&text, |name| {
            state.library.named(name).map(|gif| gif.url.clone())
         })
      });
      changed.map_or(Verdict::Keep, Verdict::Swap)
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      found::in_message(message).is_some()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      match found::in_message(message) {
         Some(gif) => STATE.with_borrow_mut(|state| state.show_naming(gif, None)),
         None => screen::toast("This message comes without a GIF"),
      }
   }

   async fn gif_chosen(_tag: u32, gif: Gif) {
      STATE.with_borrow_mut(|state| state.show_naming(found::in_picker(gif), None));
   }

   async fn run(tag: u32, call: Call) -> commands::Answer {
      if tag == SHOW_LIBRARY {
         STATE.with_borrow_mut(|state| state.show_library(String::new()));
         return commands::Answer::Nothing;
      }
      let name = name_given(&call.given);
      STATE.with_borrow(|state| {
         state.library.named(&name).map_or_else(
            || {
               commands::Answer::Reply(format!(
                  "You have no GIF called :{name}:. See yours with /gifs"
               ))
            },
            |gif| commands::Answer::Send(gif.url.clone()),
         )
      })
   }

   async fn hints(_tag: u32, _call: Call, _field: String, typed: String) -> Vec<Hint> {
      let mut hints = Vec::new();
      for gif in STATE.with_borrow(|state| state.library.matching(&typed)) {
         if hints.len() < MOST_SUGGESTIONS {
            hints.push(Hint {
               label: format!(":{}:", gif.name),
               value: gif.name,
            });
         }
      }
      hints
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      STATE.with_borrow_mut(|state| {
         match (tag, event) {
            (naming::NAME, Touch::Typed(typed)) => state.name_of_type(typed),
            (naming::NAME, Touch::Entered(typed)) => {
               state.name_of_type(typed);
               state.save_name();
            },
            (naming::SAVE, Touch::Pressed) => state.save_name(),
            (browser::SEARCH, Touch::Typed(search) | Touch::Entered(search)) => {
               state.search(search)
            },
            (_, Touch::Pressed) => state.run(tag),
            (_, Touch::Closed) => state.closed(tag),
            _ => {},
         }
      });
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      STATE.with_borrow_mut(State::offer_names);
   }

   async fn pressed(_key: String) {
      STATE.with_borrow_mut(|state| state.show_library(String::new()));
   }
}
