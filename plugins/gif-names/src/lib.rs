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
use exports::velacord::plugin::{
   commands_handler::Outcome as PlainOutcome,
   messages_handler::Verdict,
   ui_handler::Event,
};
use library::{
   Library,
   NamedGif,
};
use naming::Naming;
use velacord::plugin::{
   commands::{
      Argument,
      Command,
      Outcome,
      Parameter,
      ParameterKind,
      Suggestion,
      Value as Given,
      declare,
      register,
   },
   entities::Message,
   log::{
      Level,
      write,
   },
   messages::{
      SendHook,
      hook_send,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      Choice,
      Completion,
      Completions,
      GifAction,
      MessageAction,
      PickedGif,
      UiError,
      add_completions,
      add_gif_action,
      add_message_action,
      copy,
      insert_composer,
      toast,
   },
};

const SENDING: u32 = 1;
const MESSAGE_ROW: u32 = 2;
const PICKER_ROW: u32 = 3;
const SEND_NAMED: u32 = 4;
const OPEN_LIBRARY: u32 = 5;
const NAME_PARAMETER: &str = "name";
const MOST_COMPLETIONS: usize = 1024;
const MOST_SUGGESTIONS: usize = 25;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "replace",
      title = "Send GIFs by name",
      description = "A name between colons, like :jolly:, is sent as the GIF you gave that name",
      default = true
   )]
   replace: bool,
   #[setting(
      key = "library",
      title = "GIF library",
      description = "Look through the GIFs you named, rename or delete them"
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
   completions: Option<Completions>,
   send_hook:   Option<SendHook>,
   message_row: Option<Action>,
   picker_row:  Option<GifAction>,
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

fn note(what: &str, err: UiError) {
   write(Level::Warn, &format!("gif-names: {what}: {}", err.name()));
}

fn entry() -> Choice {
   Choice {
      label:  "Name this GIF".to_owned(),
      icon:   Some(Icon::Mana("Gif".to_owned())),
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
               insert: format!(":{}:", gif.name),
            }
         })
         .collect::<Vec<_>>();
      if rows.is_empty() || !Options::load().replace {
         return;
      }
      match add_completions(&rows) {
         Ok(completions) => self.completions = Some(completions),
         Err(err) => {
            write(
               Level::Info,
               &format!("gif-names: names are not offered while typing: {}", err.name()),
            );
         },
      }
   }

   fn open_naming(&mut self, gif: NamedGif, library_at: Option<String>) {
      self.window = None;
      match Naming::open(gif, &self.library, library_at) {
         Ok(naming) => self.window = Some(Window::Naming(naming)),
         Err(err) => {
            note("the window for the name did not open", err);
            toast("Couldn't open the window for the name");
         },
      }
   }

   fn open_library(&mut self, search: String) {
      self.window = None;
      match Browser::open(&self.library, search) {
         Ok(browser) => self.window = Some(Window::Library(browser)),
         Err(err) => {
            note("the library did not open", err);
            toast("Couldn't open your GIF library");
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
            toast(&format!("Saved as :{name}:"));
            if let Some(search) = library_at {
               self.open_library(search);
            }
         },
         Err(reason) => toast(&reason),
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
            copy(&gif.url);
            toast("Copied link");
         },
         Task::Rename => {
            let search = browser.search.clone();
            self.open_naming(gif, Some(search));
         },
         Task::Delete => {
            match self.library.delete(&gif.name) {
               Ok(()) => toast(&format!("Deleted :{}:", gif.name)),
               Err(reason) => toast(reason),
            }
            self.offer_names();
            self.refresh_library();
         },
      }
   }

   fn insert(&mut self, gif: &NamedGif) {
      match insert_composer(&format!("{} ", gif.url)) {
         Ok(()) => self.window = None,
         Err(err) => {
            note("the GIF was not put in the message box", err);
            toast("Couldn't put the GIF in the message box. Open a chat first");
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
   let send = declare(
      SEND_NAMED,
      "namedgif",
      "Send a GIF you gave a name",
      Some(&Icon::Mana("Gif".to_owned())),
      &[Parameter {
         name:        NAME_PARAMETER.to_owned(),
         description: "The name of the GIF".to_owned(),
         kind:        ParameterKind::Text,
         required:    true,
      }],
   );
   match send {
      Ok(command) => {
         if let Err(reason) = command.suggest(NAME_PARAMETER) {
            write(Level::Info, &format!("gif-names: /namedgif has no suggestions: {reason}"));
         }
         commands.push(command);
      },
      Err(err) => write(Level::Info, &format!("gif-names: no /namedgif here: {err:?}")),
   }
   match register(OPEN_LIBRARY, "gifs", "Open your library of named GIFs", Some(&Icon::Mana("Gif".to_owned()))) {
      Ok(command) => commands.push(command),
      Err(err) => write(Level::Info, &format!("gif-names: no /gifs here: {}", err.name())),
   }
   commands
}

fn name_given(arguments: &[Argument]) -> String {
   arguments
      .iter()
      .find_map(|argument| {
         match &argument.value {
            Given::Text(typed) if argument.name == NAME_PARAMETER => Some(names::tidy(typed)),
            _ => None,
         }
      })
      .unwrap_or_default()
}

struct GifNames;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [messages, http],
   description: "Lets you give GIFs a name and send them by writing :name:, with a library to look them up",
   warning: "Naming a GIF or opening the library can load the GIFs straight from the site they are on, like Tenor or Giphy. Saves the names you give with the GIF links on this PC",
   version: "1.1.4",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for GifNames {
   async fn init() -> Result<(), String> {
      let library = Library::load().ok_or("Cannot read the complete GIF library. Saved data was preserved")?;
      let message_row = add_message_action(MESSAGE_ROW, &MessageAction {
         row:         entry(),
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      });
      let picker_row = add_gif_action(PICKER_ROW, &entry());
      if let Err(err) = &message_row {
         note("no row in the menu of messages", *err);
      }
      if let Err(err) = &picker_row {
         write(Level::Info, &format!("gif-names: no row in the GIF picker here: {}", err.name()));
      }
      STATE.with_borrow_mut(|state| {
         state.library = library;
         state.message_row = message_row.ok();
         state.picker_row = picker_row.ok();
         state.send_hook = Some(hook_send(SENDING));
         state.commands = declare_commands();
         state.offer_names();
      });
      Ok(())
   }

   fn send(_tag: u32, text: String, _place: Place) -> Verdict {
      if !Options::load().replace {
         return Verdict::Keep;
      }
      let changed = STATE.with_borrow(|state| {
         names::with_links(&text, |name| state.library.named(name).map(|gif| gif.url.clone()))
      });
      changed.map_or(Verdict::Keep, Verdict::Replace)
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      found::in_message(message).is_some()
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      match found::in_message(message) {
         Some(gif) => STATE.with_borrow_mut(|state| state.open_naming(gif, None)),
         None => toast("There is no GIF in this message"),
      }
   }

   async fn gif_action(_tag: u32, gif: PickedGif) {
      STATE.with_borrow_mut(|state| state.open_naming(found::in_picker(gif), None));
   }

   async fn command_with(_tag: u32, arguments: Vec<Argument>, _place: Place) -> Outcome {
      let name = name_given(&arguments);
      STATE.with_borrow(|state| {
         state.library.named(&name).map_or_else(
            || Outcome::Reply(format!("No GIF named :{name}:. /gifs lists yours")),
            |gif| Outcome::Send(gif.url.clone()),
         )
      })
   }

   async fn command(_tag: u32, _typed: String, _place: Place) -> PlainOutcome {
      STATE.with_borrow_mut(|state| state.open_library(String::new()));
      PlainOutcome::None
   }

   async fn suggestions(
      _tag: u32,
      _parameter: String,
      typed: String,
      _arguments: Vec<Argument>,
      _place: Place,
   ) -> Vec<Suggestion> {
      STATE.with_borrow(|state| {
         state
            .library
            .matching(&typed)
            .into_iter()
            .take(MOST_SUGGESTIONS)
            .map(|gif| {
               Suggestion {
                  label: format!(":{}:", gif.name),
                  value: gif.name,
               }
            })
            .collect()
      })
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      STATE.with_borrow_mut(|state| {
         match (tag, event) {
            (naming::NAME, Event::Input(typed)) => state.type_name(typed),
            (naming::NAME, Event::Submit(typed)) => {
               state.type_name(typed);
               state.save_name();
            },
            (naming::SAVE, Event::Press) => state.save_name(),
            (browser::SEARCH, Event::Input(search) | Event::Submit(search)) => state.search(search),
            (_, Event::Press) => state.run(tag),
            (_, Event::Dismissed) => state.closed(tag),
            _ => {},
         }
      });
   }

   async fn setting_changed(_key: OptionsKey, _options: Options) {
      STATE.with_borrow_mut(State::offer_names);
   }

   async fn setting_pressed(_key: String) {
      STATE.with_borrow_mut(|state| state.open_library(String::new()));
   }
}
