mod notes;
mod window;

use velacord_sdk::{
   Message,
   Spot,
   commands,
   commands::{
      Call,
      Command,
      Field,
      Given,
      Slash,
   },
   events,
   events::{
      Event,
      Heard,
      Listener,
      Only,
   },
   marks,
   marks::{
      Drawing,
      Marker,
      Place,
   },
   menus,
   menus::{
      Entry,
      Menu,
      Row,
   },
   screen,
   view::Touch,
};

velacord_sdk::options! {
   show_text = switch(on),
      "Show the note, not only its label";

   label = line("Note:"),
      "Label in front of every note";

   length = number(60.0),
      "Letters to show",
      "From 10 to 150";

   tint = one_of Tint {
      *Yellow "Yellow",
      Green "Green",
   },
      "Color of the notes";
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

velacord_sdk::memory! {
   PARTS: Option<Parts>;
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
      let row_for_menu = Row::new("Write a note", "Pencil");
      let everywhere = Only::ALL;
      PARTS.set(Some((
         marks::add(Hook::NoteLine, Place::MessageContent, 0)?,
         menus::add(Hook::MenuRow, Menu::Message, &row_for_menu)?,
         events::listen(Hook::MessageDeleted, Event::MessageDelete, everywhere)?,
         Slash::new("mynotes", "Shows your notes")
            .asks([Field::text("search", "Only notes with this word in them")])
            .add(Hook::ListCommand)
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
      Some(Drawing::words(
         format!("{} {start}", options.label),
         match options.tint {
            Tint::Yellow => 0xFFF0_B232,
            Tint::Green => 0xFF43_B581,
         },
      ))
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
