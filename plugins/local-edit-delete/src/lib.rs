use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   entities::Message,
   log::{
      Level,
      write,
   },
   rewrite::{
      enqueue,
      enqueue_update,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      Align,
      Button,
      ButtonStyle,
      Choice,
      Component,
      Dialog,
      DialogSize,
      Input,
      InputStyle,
      MessageAction,
      Mounted,
      Node,
      Space,
      Stack,
      UiError,
      add_message_action,
      open_dialog,
      toast,
   },
};
use velacord_sdk::Event as GatewayEvent;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Hide,
   Edit,
   Part,
   Field,
   Save,
   Cancel,
}

struct Editing {
   copy:     Message,
   draft:    String,
   _nodes:   Vec<Node>,
   _mounted: Mounted,
}

thread_local! {
   static ACTIONS: RefCell<Vec<Action>> = const { RefCell::new(Vec::new()) };
   static EDITING: RefCell<Option<Editing>> = const { RefCell::new(None) };
}

fn row(label: &str, icon: &str) -> MessageAction {
   MessageAction {
      row:         Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Mana(icon.to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: false,
      children:    Vec::new(),
   }
}

fn hide(message: &Message) -> Result<(), String> {
   let (Some(id), Some(channel)) = (message.id(), message.channel()) else {
      return Err("message without id or channel".to_owned());
   };
   let guild = message
      .guild()
      .map(|guild| format!(r#","guild_id":"{guild}""#))
      .unwrap_or_default();
   let delete = format!(r#"{{"id":"{id}","channel_id":"{channel}"{guild}}}"#);
   enqueue(GatewayEvent::MessageDelete.name(), &delete).map_err(|err| format!("{err:?}"))
}

fn node(tag: Hook, component: &Component) -> Result<Node, UiError> {
   Node::create(tag.into(), component)
}

fn button(tag: Hook, label: &str, style: ButtonStyle) -> Result<Node, UiError> {
   node(tag, &Component::Button(Button {
      label: label.to_owned(),
      icon: None,
      style,
      active: false,
      disabled: false,
   }))
}

fn open_editor(message: &Message) -> Result<(), String> {
   let copy = message.detach().map_err(|err| format!("{err:?}"))?;
   let current = copy.content().unwrap_or_default();
   let ui = |err: UiError| err.name().to_owned();
   let stack = |align| Stack {
      gap: Space::Sm,
      align,
      wrap: false,
   };
   let root = node(Hook::Part, &Component::Column(stack(Align::Stretch))).map_err(ui)?;
   let field = node(Hook::Field, &Component::Input(Input {
      initial:     current.clone(),
      placeholder: "What this message should say on your screen".to_owned(),
      style:       InputStyle::Plain,
      multiline:   true,
   }))
   .map_err(ui)?;
   root.insert(&field, None);
   let footer = node(Hook::Part, &Component::Row(stack(Align::End))).map_err(ui)?;
   let cancel = button(Hook::Cancel, "Cancel", ButtonStyle::Secondary).map_err(ui)?;
   let save = button(Hook::Save, "Show this text", ButtonStyle::Primary).map_err(ui)?;
   footer.insert(&cancel, None);
   footer.insert(&save, None);
   let mounted = open_dialog(
      &Dialog {
         title:    "Edit on this device".to_owned(),
         subtitle: Some("Only you see this change. Nothing is sent to Discord.".to_owned()),
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )
   .map_err(ui)?;
   EDITING.set(Some(Editing {
      copy,
      draft: current,
      _nodes: vec![root, field, footer, cancel, save],
      _mounted: mounted,
   }));
   Ok(())
}

fn apply_edit() {
   let Some(editing) = EDITING.take() else {
      return;
   };
   let applied = editing
      .copy
      .set_content(&editing.draft)
      .map_err(|err| format!("{err:?}"))
      .and_then(|()| enqueue_update(&editing.copy).map_err(|err| format!("{err:?}")));
   match applied {
      Ok(()) => toast("Changed on your screen only"),
      Err(err) => {
         write(Level::Warn, &format!("local-edit-delete: {err}"));
         toast("Couldn't change this message");
      },
   }
}

struct LocalEditDelete;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [rewrite],
   description: "Hides or changes a message on your screen only, without sending anything to Discord",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for LocalEditDelete {
   async fn init() -> Result<(), String> {
      let hide_action =
         add_message_action(Hook::Hide.into(), &row("Hide on this device", "EyeSlash")).map_err(|err| err.name())?;
      let edit_action =
         add_message_action(Hook::Edit.into(), &row("Edit on this device", "Pencil")).map_err(|err| err.name())?;
      ACTIONS.set(vec![hide_action, edit_action]);
      Ok(())
   }

   async fn message_action(tag: Hook, _child: Option<u32>, message: &Message) {
      match tag {
         Hook::Hide => {
            match hide(message) {
               Ok(()) => toast("Hidden on your screen only"),
               Err(err) => {
                  write(Level::Warn, &format!("local-edit-delete: {err}"));
                  toast("Couldn't hide this message");
               },
            }
         },
         Hook::Edit => {
            if let Err(err) = open_editor(message) {
               write(Level::Warn, &format!("local-edit-delete: {err}"));
               toast("Couldn't open the editor for this message");
            }
         },
         _ => {},
      }
   }

   async fn ui_event(tag: Hook, event: Event, _place: Place) {
      match (tag, event) {
         (Hook::Field, Event::Input(text)) => {
            EDITING.with_borrow_mut(|editing| {
               if let Some(editing) = editing {
                  editing.draft = text;
               }
            });
         },
         (Hook::Field, Event::Submit(text)) => {
            EDITING.with_borrow_mut(|editing| {
               if let Some(editing) = editing {
                  editing.draft = text;
               }
            });
            apply_edit();
         },
         (Hook::Save, Event::Press) => apply_edit(),
         (Hook::Cancel, Event::Press) | (_, Event::Dismissed) => {
            EDITING.take();
         },
         _ => {},
      }
   }
}
