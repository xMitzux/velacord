mod browser;
mod found;
mod library;
mod names;
mod naming;
mod parts;

use std::cell::RefCell;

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
   Icon,
   Message,
   Spot,
   Trouble,
   Verdict,
   app,
   chat::{
      self,
      Completion,
   },
   commands::{
      self,
      Call,
      Command,
      Field,
      Form,
      Given,
      Hint,
      Takes,
   },
   menus::{
      self,
      Choice,
      Entry,
      Gif,
      Menu,
      Row,
   },
   screen,
   typing::{
      self,
      Moment,
   },
   view::Touch,
};

const SENDING: u32 = 1;
const MESSAGE_ROW: u32 = 2;
const PICKER_ROW: u32 = 3;
const SEND_NAMED: u32 = 4;
const OPEN_LIBRARY: u32 = 5;
const NAME_PARAMETER: &str = "name";
const MOST_COMPLETIONS: usize = 1024;
const MOST_SUGGESTIONS: usize = 25;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "replace",
      title = "Send GIFs by name",
      about = "A name between colons, like :jolly:, is sent as the GIF you gave that name",
      usual = true
   )]
   replace: bool,
   #[option(
      key = "library",
      title = "GIF library",
      about = "Look through the GIFs you named, rename or delete them"
   )]
   #[expect(dead_code, reason = "a button has no value to read")]
   library: (),
}

enum Window {
   Naming(Naming),
   Library(Browser),
}

struct State {
   library:     Library,
   window:      Option<Window>,
   completions: Option<chat::Watch>,
   send_hook:   Option<typing::Watch>,
   message_row: Option<Entry>,
   picker_row:  Option<Entry>,
   commands:    Vec<Command>,
}

thread_local! {
   static STATE: RefCell<State> = const {
      RefCell::new(State {
         library:     Library::empty(),
         window:      None,
         completions: None,
         send_hook:   None,
         message_row: None,
         picker_row:  None,
         commands:    Vec::new(),
      })
   };
}

fn note(what: &str, err: Trouble) {
   app::warn(&format!("gif-names: {what}: {}", err.name()));
}

fn entry() -> Choice {
   Choice {
      label:  "Name this GIF".to_owned(),
      icon:   Some(Icon::Named("Gif".to_owned())),
      danger: false,
   }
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

   fn open_naming(&mut self, gif: NamedGif, library_at: Option<String>) {
      self.window = None;
      match Naming::open(gif, &self.library, library_at) {
         Ok(naming) => self.window = Some(Window::Naming(naming)),
         Err(err) => {
            note("the window for the name did not open", err);
            screen::toast("Couldn't open the window for the name");
         },
      }
   }

   fn open_library(&mut self, search: String) {
      self.window = None;
      match Browser::open(&self.library, search) {
         Ok(browser) => self.window = Some(Window::Library(browser)),
         Err(err) => {
            note("the library did not open", err);
            screen::toast("Couldn't open your GIF library");
         },
      }
   }

   fn type_name(&mut self, typed: String) {
      if let Some(Window::Naming(naming)) = &mut self.window
         && let Err(err) = naming.type_name(typed, &self.library)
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
            screen::toast(&format!("Saved as :{name}:"));
            if let Some(search) = library_at {
               self.open_library(search);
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
            self.open_naming(gif, Some(search));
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

fn declare_commands() -> Vec<Command> {
   let mut commands = Vec::new();
   let send = commands::add(
      SEND_NAMED,
      "namedgif",
      "Send a GIF you gave a name",
      Some(&Icon::Named("Gif".to_owned())),
      &Form::Fields(vec![Field {
         name: NAME_PARAMETER.to_owned(),
         about: "The name of the GIF".to_owned(),
         takes: Takes::Text,
         needed: true,
         hints: true,
         ..Field::default()
      }]),
   );
   match send {
      Ok(command) => commands.push(command),
      Err(err) => app::note(&format!("gif-names: no /namedgif here: {err:?}")),
   }
   match commands::add(
      OPEN_LIBRARY,
      "gifs",
      "Open your library of named GIFs",
      Some(&Icon::Named("Gif".to_owned())),
      &Form::Words,
   ) {
      Ok(command) => commands.push(command),
      Err(err) => app::note(&format!("gif-names: no /gifs here: {}", err.name())),
   }
   commands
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
      let library =
         Library::load().ok_or("Cannot read the complete GIF library. Saved data was preserved")?;
      let message_row = menus::add(MESSAGE_ROW, Menu::Message, &Row {
         face:       entry(),
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      });
      let picker_row = menus::add(PICKER_ROW, Menu::Gif, &Row::of(entry()));
      if let Err(err) = &message_row {
         note("no row in the menu of messages", *err);
      }
      if let Err(err) = &picker_row {
         app::note(&format!(
            "gif-names: no row in the GIF picker here: {}",
            err.name()
         ));
      }
      let hook = typing::follow(SENDING, Moment::Send)?;
      STATE.with_borrow_mut(|state| {
         state.library = library;
         state.message_row = message_row.ok();
         state.picker_row = picker_row.ok();
         state.send_hook = Some(hook);
         state.commands = declare_commands();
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
         Some(gif) => STATE.with_borrow_mut(|state| state.open_naming(gif, None)),
         None => screen::toast("There is no GIF in this message"),
      }
   }

   async fn gif_chosen(_tag: u32, gif: Gif) {
      STATE.with_borrow_mut(|state| state.open_naming(found::in_picker(gif), None));
   }

   async fn run(tag: u32, call: Call) -> commands::Answer {
      if tag == OPEN_LIBRARY {
         STATE.with_borrow_mut(|state| state.open_library(String::new()));
         return commands::Answer::Nothing;
      }
      let name = name_given(&call.given);
      STATE.with_borrow(|state| {
         state.library.named(&name).map_or_else(
            || commands::Answer::Reply(format!("No GIF named :{name}:. /gifs lists yours")),
            |gif| commands::Answer::Send(gif.url.clone()),
         )
      })
   }

   async fn hints(_tag: u32, _call: Call, _field: String, typed: String) -> Vec<Hint> {
      STATE.with_borrow(|state| {
         state
            .library
            .matching(&typed)
            .into_iter()
            .take(MOST_SUGGESTIONS)
            .map(|gif| {
               Hint {
                  label: format!(":{}:", gif.name),
                  value: gif.name,
               }
            })
            .collect()
      })
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      STATE.with_borrow_mut(|state| {
         match (tag, event) {
            (naming::NAME, Touch::Typed(typed)) => state.type_name(typed),
            (naming::NAME, Touch::Entered(typed)) => {
               state.type_name(typed);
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
      STATE.with_borrow_mut(|state| state.open_library(String::new()));
   }
}
