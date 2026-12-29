mod notes;
mod window;

use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   commands::{
      self,
      Call,
      Command,
      Field,
      Form,
      Given,
      Takes,
   },
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   marks::{
      self,
      Drawing,
      Marker,
      Piece,
      Place,
   },
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   screen,
   view::Touch,
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
#[repr(u32)]
enum Tint {
   #[offer(value = "yellow", label = "Yellow")]
   Yellow = 0xFFF0_B232,
   #[offer(value = "green", label = "Green")]
   Green  = 0xFF43_B581,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "showText",
      title = "Show the note, not only its label",
      usual = true
   )]
   show_text: bool,
   #[option(key = "label", title = "Label in front of every note", usual = "Note:")]
   label:     String,
   #[option(
      key = "length",
      title = "Letters to show",
      about = "From 10 to 150",
      usual = 60.0
   )]
   length:    f64,
   #[option(key = "tint", title = "Color of the notes", usual = Tint::Yellow)]
   tint:      Tint,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   MenuRow,
   NoteLine,
   MessageDeleted,
   ListCommand,
   Window,
   Draft,
   Save,
   Remove,
}

type Parts = (Marker, Entry, Listener, Command);

thread_local! {
   static PARTS: RefCell<Option<Parts>> = const { RefCell::new(None) };
}

fn redraw(message: Option<u64>) {
   PARTS.with_borrow(|parts| {
      if let Some((note_line, ..)) = parts {
         note_line.refresh(message);
      }
   });
}

struct Example;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "A small plugin to learn from: write notes on messages and find them again with /mynotes",
   version: "0.4.2",
   author: "Velacord",
   warning: "Saves your notes, with the ID of each message, on this device",
   enabled: false,
   unlisted: true,
)]
impl Plugin for Example {
   async fn start() -> Result<(), String> {
      let menu_row = Row {
         face:       Choice {
            label:  "Write a note".to_owned(),
            icon:   Some(Icon::Named("Pencil".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   Vec::new(),
      };
      let search = Form::Fields(vec![Field {
         name: "search".to_owned(),
         about: "Only notes with this word in them".to_owned(),
         takes: Takes::Text,
         ..Default::default()
      }]);
      let everywhere = Only::ALL;
      PARTS.set(Some((
         marks::add(Hook::NoteLine, Place::MessageContent, 0)?,
         menus::add(Hook::MenuRow, Menu::Message, &menu_row)?,
         events::listen(Hook::MessageDeleted, Event::MessageDelete, everywhere)?,
         commands::add(
            Hook::ListCommand,
            "mynotes",
            "Shows your notes",
            None,
            &search,
         )
         .map_err(|err| format!("/mynotes could not be added: {err:?}"))?,
      )));
      Ok(())
   }

   fn draw(_tag: Hook, message: u64) -> Option<Drawing> {
      let note = notes::on(message)?;
      let options = Options::load();
      let most = if options.show_text {
         options.length.clamp(10.0, 150.0) as usize
      } else {
         0
      };
      let start = note.chars().take(most).collect::<String>();
      Some(Drawing {
         pieces: vec![Piece {
            text:    format!("{} {start}", options.label),
            color:   Some(options.tint as u32),
            symbols: Vec::new(),
         }],
         wash:   None,
      })
   }

   async fn message_chosen(_tag: Hook, _child: Option<u32>, message: &Message) {
      if !matches!(message.id("id").map(window::open), Some(Ok(()))) {
         screen::toast("The note can't be opened here");
      }
   }

   async fn touched(tag: Hook, event: Touch, _place: Spot) {
      window::react(tag, event);
   }

   async fn run(_tag: Hook, call: Call) -> commands::Answer {
      let word = match call.given.first().map(|argument| &argument.1) {
         Some(Given::Text(word)) => word.as_str(),
         _ => "",
      };
      commands::Answer::Reply(notes::list(word))
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      if let Some(message) = payload
         .id("id")
         .filter(|message| notes::on(*message).is_some())
      {
         let problem = notes::write(message, "").err();
         screen::toast(
            problem
               .as_deref()
               .unwrap_or("A message was deleted, and your note on it too"),
         );
      }
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      redraw(None);
   }

   async fn account(_user: u64) {
      window::close();
      redraw(None);
   }
}
