mod notes;
mod window;

use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   commands,
   entities::Message,
   gateway,
   types,
   ui,
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
#[repr(u32)]
enum Tint {
   #[choice(value = "yellow", label = "Yellow")]
   Yellow = 0xFFF0_B232,
   #[choice(value = "green", label = "Green")]
   Green = 0xFF43_B581,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(key = "showText", title = "Show the note, not only its label", default = true)]
   show_text: bool,
   #[setting(key = "label", title = "Label in front of every note", default = "Note:")]
   label:     String,
   #[setting(key = "length", title = "Letters to show", description = "From 10 to 150", default = 60.0)]
   length:    f64,
   #[setting(key = "tint", title = "Color of the notes", default = Tint::Yellow)]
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

type Parts = (ui::Decorator, ui::Action, gateway::Subscription, commands::Command);

thread_local! {
   static PARTS: RefCell<Option<Parts>> = const { RefCell::new(None) };
}

fn redraw(message: Option<u64>) {
   PARTS.with_borrow(|parts| {
      if let Some((note_line, ..)) = parts {
         note_line.invalidate(message);
      }
   });
}

struct Example;

#[velacord_sdk::plugin(
   grants: [gateway],
   settings: Options,
   tags: Hook,
   description: "A small plugin to learn from: write notes on messages and find them again with /mynotes",
   version: "0.4.2",
   author: "Velacord",
   warning: "Saves your notes, with the ID of each message, on this device",
   enabled: false,
   unlisted: true,
)]
impl Plugin for Example {
   async fn init() -> Result<(), String> {
      let menu_row = ui::MessageAction {
         row:         ui::Choice {
            label:  "Write a note".to_owned(),
            icon:   Some(types::Icon::Mana("Pencil".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    Vec::new(),
      };
      let search = commands::CommandShape::Options(vec![commands::CommandOption {
         name: "search".to_owned(),
         description: "Only notes with this word in them".to_owned(),
         kind: commands::OptionKind::Text,
         ..Default::default()
      }]);
      let everywhere = gateway::Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      PARTS.set(Some((
         ui::decorate(Hook::NoteLine.into(), velacord_sdk::Decoration::MessageContent.name(), 0)?,
         ui::add_message_action(Hook::MenuRow.into(), &menu_row)?,
         gateway::subscribe(Hook::MessageDeleted.into(), velacord_sdk::Event::MessageDelete.name(), everywhere)?,
         commands::declare_command(Hook::ListCommand.into(), "mynotes", "Shows your notes", None, &search)
            .map_err(|err| format!("/mynotes could not be added: {err:?}"))?,
      )));
      Ok(())
   }

   fn render(_tag: Hook, message: u64) -> Option<ui::Rendered> {
      let note = notes::on(message)?;
      let options = Options::load();
      let most = if options.show_text { options.length.clamp(10.0, 150.0) as usize } else { 0 };
      let start = note.chars().take(most).collect::<String>();
      Some(ui::Rendered {
         pieces: vec![ui::Piece {
            text:  format!("{} {start}", options.label),
            color: Some(options.tint as u32),
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn message_action(_tag: Hook, _child: Option<u32>, message: &Message) {
      if !matches!(message.id().map(window::open), Some(Ok(()))) {
         ui::toast("The note can't be opened here");
      }
   }

   async fn ui_event(tag: Hook, event: Event, _place: types::Place) {
      window::react(tag, event);
   }

   async fn invoked(_tag: Hook, call: commands::Invocation, _place: types::Place) -> commands::Outcome {
      let word = match call.arguments.first().map(|argument| &argument.value) {
         Some(commands::OptionValue::Text(word)) => word.as_str(),
         _ => "",
      };
      commands::Outcome::Reply(notes::list(word))
   }

   async fn gateway_event(_tag: Hook, payload: &gateway::Payload) {
      if let Some(message) = payload.id().filter(|message| notes::on(*message).is_some()) {
         let problem = notes::write(message, "").err();
         ui::toast(problem.as_deref().unwrap_or("A message was deleted, and your note on it too"));
      }
   }

   async fn setting_changed(_key: OptionsKey, _options: Options) {
      redraw(None);
   }

   async fn account_switched(_user: u64) {
      window::close();
      redraw(None);
   }
}
