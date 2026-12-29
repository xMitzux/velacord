use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Trouble,
   app,
   events::{
      self,
      Event,
   },
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
   },
   view::{
      Align,
      Button,
      ButtonLook,
      Gap,
      Input,
      InputLook,
      Node,
      Part,
      Stack,
      Touch,
   },
};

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
   _mounted: Shown,
}

thread_local! {
   static ACTIONS: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
   static EDITING: RefCell<Option<Editing>> = const { RefCell::new(None) };
}

fn row(label: &str, icon: &str) -> Row {
   Row {
      face:       Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Named(icon.to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: false,
      children:   Vec::new(),
   }
}

fn hide(message: &Message) -> Result<(), String> {
   let (Some(id), Some(channel)) = (message.id("id"), message.channel()) else {
      return Err("message without id or channel".to_owned());
   };
   let guild = message
      .guild()
      .map(|guild| format!(r#","guild_id":"{guild}""#))
      .unwrap_or_default();
   let delete = format!(r#"{{"id":"{id}","channel_id":"{channel}"{guild}}}"#);
   events::feed(events::Event::MessageDelete, &delete).map_err(|err| format!("{err:?}"))
}

fn node(tag: Hook, component: &Part) -> Result<Node, Trouble> {
   Node::new(tag.into(), component)
}

fn button(tag: Hook, label: &str, style: ButtonLook) -> Result<Node, Trouble> {
   node(
      tag,
      &Part::Button(Button {
         label:    label.to_owned(),
         icon:     None,
         look:     style,
         active:   false,
         disabled: false,
      }),
   )
}

fn open_editor(message: &Message) -> Result<(), String> {
   let copy = message.copy().ok_or("this message can't be copied")?;
   let current = copy.content().unwrap_or_default();
   let ui = |err: Trouble| err.name().to_owned();
   let stack = |align| {
      Stack {
         gap: Gap::Small,
         align,
         wraps: false,
      }
   };
   let root = node(Hook::Part, &Part::Column(stack(Align::Stretch))).map_err(ui)?;
   let field = node(
      Hook::Field,
      &Part::Input(Input {
         text:       current.clone(),
         hint:       "What this message should say on your screen".to_owned(),
         look:       InputLook::Normal,
         many_lines: true,
      }),
   )
   .map_err(ui)?;
   root.put(&field, None);
   let footer = node(Hook::Part, &Part::Row(stack(Align::End))).map_err(ui)?;
   let cancel = button(Hook::Cancel, "Cancel", ButtonLook::Second).map_err(ui)?;
   let save = button(Hook::Save, "Show this text", ButtonLook::Main).map_err(ui)?;
   footer.put(&cancel, None);
   footer.put(&save, None);
   let mounted = screen::open_dialog(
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
      .put_text("content", &editing.draft)
      .map_err(|err| format!("{err:?}"))
      .and_then(|()| {
         events::feed(Event::MessageUpdate, &editing.copy.json(false))
            .map_err(|err| format!("{err:?}"))
      });
   match applied {
      Ok(()) => screen::toast("Changed on your screen only"),
      Err(err) => {
         app::warn(&format!("local-edit-delete: {err}"));
         screen::toast("Couldn't change this message");
      },
   }
}

struct LocalEditDelete;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Hides or changes a message on your screen only, without sending anything to Discord",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for LocalEditDelete {
   async fn start() -> Result<(), String> {
      let hide_action = menus::add(
         Hook::Hide,
         Menu::Message,
         &row("Hide on this device", "EyeSlash"),
      )
      .map_err(|err| err.name())?;
      let edit_action = menus::add(
         Hook::Edit,
         Menu::Message,
         &row("Edit on this device", "Pencil"),
      )
      .map_err(|err| err.name())?;
      ACTIONS.set(vec![hide_action, edit_action]);
      Ok(())
   }

   async fn message_chosen(tag: Hook, _child: Option<u32>, message: &Message) {
      match tag {
         Hook::Hide => {
            match hide(message) {
               Ok(()) => screen::toast("Hidden on your screen only"),
               Err(err) => {
                  app::warn(&format!("local-edit-delete: {err}"));
                  screen::toast("Couldn't hide this message");
               },
            }
         },
         Hook::Edit => {
            if let Err(err) = open_editor(message) {
               app::warn(&format!("local-edit-delete: {err}"));
               screen::toast("Couldn't open the editor for this message");
            }
         },
         _ => {},
      }
   }

   async fn touched(tag: Hook, event: Touch, _place: Spot) {
      match (tag, event) {
         (Hook::Field, Touch::Typed(text)) => {
            EDITING.with_borrow_mut(|editing| {
               if let Some(editing) = editing {
                  editing.draft = text;
               }
            });
         },
         (Hook::Field, Touch::Entered(text)) => {
            EDITING.with_borrow_mut(|editing| {
               if let Some(editing) = editing {
                  editing.draft = text;
               }
            });
            apply_edit();
         },
         (Hook::Save, Touch::Pressed) => apply_edit(),
         (Hook::Cancel, Touch::Pressed) | (_, Touch::Closed) => {
            EDITING.take();
         },
         _ => {},
      }
   }
}
