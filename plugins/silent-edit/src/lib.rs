use std::{
   cell::RefCell,
   collections::HashMap,
};

use exports::velacord::plugin::ui_handler::Event as UiEvent;
use velacord::plugin::{
   commands::{
      Command,
      CommandOption,
      CommandShape,
      Invocation,
      OptionKind,
      OptionValue,
      Outcome,
      declare_command,
   },
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   entities::Message,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      sleep,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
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
use velacord_sdk::Event;

const SUPPRESS_NOTIFICATIONS: u64 = 1 << 12;
const DELETE_DELAY_MS: u32 = 400;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "silent",
      title = "Send without a notification",
      description = "The new message doesn't ping anyone again",
      default = true
   )]
   silent: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Command,
   Created,
   Deleted,
   Action,
   Part,
   Field,
   Replace,
   Cancel,
}

#[derive(Clone)]
struct Original {
   id:         u64,
   channel:    u64,
   reply_to:   Option<u64>,
   reply_ping: bool,
}

struct Editing {
   original: Original,
   draft:    String,
   _nodes:   Vec<Node>,
   _mounted: Mounted,
}

#[derive(Default)]
struct State {
   last:    HashMap<u64, Original>,
   hooks:   Vec<Subscription>,
   action:  Option<Action>,
   command: Option<Command>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static EDITING: RefCell<Option<Editing>> = const { RefCell::new(None) };
   static OPTIONS: RefCell<Option<Options>> = const { RefCell::new(None) };
}

fn silent_on() -> bool {
   OPTIONS.with_borrow_mut(|cached| cached.get_or_insert_with(Options::load).silent)
}

fn quoted(text: &str) -> String {
   let mut out = String::with_capacity(text.len() + 2);
   out.push('"');
   for letter in text.chars() {
      match letter {
         '"' => out.push_str("\\\""),
         '\\' => out.push_str("\\\\"),
         '\n' => out.push_str("\\n"),
         '\r' => out.push_str("\\r"),
         '\t' => out.push_str("\\t"),
         letter if u32::from(letter) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(letter))),
         letter => out.push(letter),
      }
   }
   out.push('"');
   out
}

fn id_of(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value.text().and_then(|text| text.parse().ok()).or_else(|| value.unsigned())
}

fn own(message: &Message) -> bool {
   let me = current_user();
   me.is_some() && message.author().and_then(|author| author.id()) == me
}

fn original_of(message: &Message) -> Option<Original> {
   Some(Original {
      id:         message.id()?,
      channel:    message.channel()?,
      reply_to:   message.reply_to(),
      reply_ping: message.reply_ping(),
   })
}

async fn last_in_store(channel: u64, me: u64) -> Option<Original> {
   let rows = sql(
      "SELECT CAST(v AS TEXT) FROM messages WHERE k > ? AND k <= ? \
       AND CAST(json_extract(CAST(v AS TEXT), '$.author.id') AS TEXT) = ? ORDER BY k DESC LIMIT 1"
         .to_owned(),
      vec![
         format!("{channel:020}:"),
         format!("{channel:020}:{:020}", u64::MAX),
         me.to_string(),
      ],
   )
   .await
   .ok()?;
   let text = match rows.rows.first()?.first()? {
      Cell::Text(text) => text.clone(),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok()?,
      _ => return None,
   };
   let message = Value::parse(&text)?;
   let reference = message.get("message_reference");
   let reply_to = reference.and_then(|reference| id_of(reference.get("message_id")));
   Some(Original {
      id: id_of(message.get("id"))?,
      channel,
      reply_to,
      reply_ping: false,
   })
}

fn body(original: &Original, text: &str) -> String {
   let flags = if silent_on() { SUPPRESS_NOTIFICATIONS } else { 0 };
   let reference = original
      .reply_to
      .map(|reply| {
         format!(
            r#","message_reference":{{"message_id":"{reply}","channel_id":"{}","fail_if_not_exists":false}},"allowed_mentions":{{"parse":["users","roles","everyone"],"replied_user":{}}}"#,
            original.channel, original.reply_ping
         )
      })
      .unwrap_or_default();
   format!(r#"{{"content":{},"flags":{flags}{reference}}}"#, quoted(text))
}

enum Failure {
   NotSent,
   NotDeleted,
}

async fn replace(original: &Original, text: &str) -> Result<(), Failure> {
   let sent = send(Write {
      method: WriteMethod::Post,
      path:   format!("/channels/{}/messages", original.channel),
      body:   Some(body(original, text)),
   })
   .await;
   match sent {
      Ok(response) if (200..300).contains(&response.status) => {},
      Ok(response) => {
         write(Level::Warn, &format!("silent-edit: sending answered HTTP {}", response.status));
         return Err(Failure::NotSent);
      },
      Err(err) => {
         write(Level::Warn, &format!("silent-edit: sending failed: {err:?}"));
         return Err(Failure::NotSent);
      },
   }
   sleep(DELETE_DELAY_MS).await;
   let deleted = send(Write {
      method: WriteMethod::Delete,
      path:   format!("/channels/{}/messages/{}", original.channel, original.id),
      body:   None,
   })
   .await;
   match deleted {
      Ok(response) if (200..300).contains(&response.status) || response.status == 404 => Ok(()),
      Ok(response) => {
         write(Level::Warn, &format!("silent-edit: deleting answered HTTP {}", response.status));
         Err(Failure::NotDeleted)
      },
      Err(err) => {
         write(Level::Warn, &format!("silent-edit: deleting failed: {err:?}"));
         Err(Failure::NotDeleted)
      },
   }
}

async fn replace_and_tell(original: Original, text: &str) {
   STATE.with_borrow_mut(|state| {
      if state.last.get(&original.channel).is_some_and(|last| last.id == original.id) {
         state.last.remove(&original.channel);
      }
   });
   match replace(&original, text).await {
      Ok(()) => toast("Message replaced without the edited tag"),
      Err(Failure::NotSent) => toast("Couldn't send the new message, so your old one stays"),
      Err(Failure::NotDeleted) => toast("Sent the new message, but couldn't delete the old one"),
   }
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

fn open_editor(original: Original, current: String) -> Result<(), UiError> {
   let stack = |align| Stack {
      gap: Space::Sm,
      align,
      wrap: false,
   };
   let root = node(Hook::Part, &Component::Column(stack(Align::Stretch)))?;
   let field = node(Hook::Field, &Component::Input(Input {
      initial:     current.clone(),
      placeholder: "The new text for this message".to_owned(),
      style:       InputStyle::Plain,
      multiline:   true,
   }))?;
   root.insert(&field, None);
   let footer = node(Hook::Part, &Component::Row(stack(Align::End)))?;
   let cancel = button(Hook::Cancel, "Cancel", ButtonStyle::Secondary)?;
   let save = button(Hook::Replace, "Replace message", ButtonStyle::Primary)?;
   footer.insert(&cancel, None);
   footer.insert(&save, None);
   let mounted = open_dialog(
      &Dialog {
         title:    "Edit without the edited tag".to_owned(),
         subtitle: Some("Your message is sent again with this text and the old one is deleted.".to_owned()),
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )?;
   EDITING.set(Some(Editing {
      original,
      draft: current,
      _nodes: vec![root, field, footer, cancel, save],
      _mounted: mounted,
   }));
   Ok(())
}

async fn finish_editing() {
   let Some(editing) = EDITING.take() else {
      return;
   };
   let text = editing.draft.trim().to_owned();
   if text.is_empty() {
      toast("Type some text first");
      return;
   }
   replace_and_tell(editing.original, &text).await;
}

fn shape() -> CommandShape {
   CommandShape::Options(vec![CommandOption {
      name: "text".to_owned(),
      description: "The new text for your last message here".to_owned(),
      kind: OptionKind::Text,
      required: true,
      max_length: Some(2000),
      ..Default::default()
   }])
}

struct SilentEdit;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [gateway, discord_write],
   description: "Changes your last message without the edited tag by sending it again as new text and deleting the old one. Attachments, reactions and pins of the old message are lost",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for SilentEdit {
   async fn init() -> Result<(), String> {
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = [(Hook::Created, Event::MessageCreate), (Hook::Deleted, Event::MessageDelete)]
         .into_iter()
         .filter_map(|(hook, event)| {
            subscribe(hook.into(), event.name(), all)
               .inspect_err(|err| write(Level::Info, &format!("silent-edit: {} not tracked: {err:?}", event.name())))
               .ok()
         })
         .collect();
      let command = declare_command(
         Hook::Command.into(),
         "silentedit",
         "Replaces your last message here without the edited tag",
         None,
         &shape(),
      )
      .inspect_err(|err| write(Level::Info, &format!("silent-edit: no command: {err:?}")))
      .ok();
      let action = add_message_action(Hook::Action.into(), &MessageAction {
         row:         Choice {
            label:  "Edit without edited tag".to_owned(),
            icon:   Some(Icon::Mana("Pencil".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })
      .inspect_err(|err| write(Level::Info, &format!("silent-edit: no message action: {}", err.name())))
      .ok();
      if command.is_none() && action.is_none() {
         return Err("Silent Edit has no place to show up in this Discord version".to_owned());
      }
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
         state.action = action;
      });
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      match tag {
         Hook::Created => {
            let Some(me) = current_user() else {
               return;
            };
            if payload.author() != Some(me) {
               return;
            }
            let Some(original) = payload.message().as_ref().and_then(original_of) else {
               return;
            };
            STATE.with_borrow_mut(|state| {
               state.last.insert(original.channel, original);
            });
         },
         Hook::Deleted => {
            let (Some(id), Some(channel)) = (payload.id(), payload.channel()) else {
               return;
            };
            STATE.with_borrow_mut(|state| {
               if state.last.get(&channel).is_some_and(|last| last.id == id) {
                  state.last.remove(&channel);
               }
            });
         },
         _ => {},
      }
   }

   async fn invoked(_tag: Hook, invocation: Invocation, place: Place) -> Outcome {
      let Some(channel) = place.channel else {
         toast("Open a chat first");
         return Outcome::None;
      };
      let text = invocation.arguments.into_iter().find_map(|argument| {
         match argument.value {
            OptionValue::Text(text) => Some(text),
            _ => None,
         }
      });
      let Some(text) = text.map(|text| text.trim().to_owned()).filter(|text| !text.is_empty()) else {
         toast("Type the new text after /silentedit");
         return Outcome::None;
      };
      let tracked = STATE.with_borrow(|state| state.last.get(&channel).cloned());
      let found = match tracked {
         Some(found) => Some(found),
         None => {
            match current_user() {
               Some(me) => last_in_store(channel, me).await,
               None => None,
            }
         },
      };
      let Some(original) = found else {
         toast("Couldn't find a message of yours here to replace");
         return Outcome::None;
      };
      replace_and_tell(original, &text).await;
      Outcome::None
   }

   fn action_visible(_tag: Hook, message: &Message) -> bool {
      own(message)
   }

   async fn message_action(_tag: Hook, _child: Option<u32>, message: &Message) {
      if !own(message) {
         toast("You can only do this with your own messages");
         return;
      }
      let Some(original) = original_of(message) else {
         toast("Couldn't read this message");
         return;
      };
      let current = message.content().unwrap_or_default();
      if let Err(err) = open_editor(original, current) {
         write(Level::Warn, &format!("silent-edit: no editor: {}", err.name()));
         toast("Couldn't open the editor. Use /silentedit instead");
      }
   }

   async fn ui_event(tag: Hook, event: UiEvent, _place: Place) {
      match (tag, event) {
         (Hook::Field, UiEvent::Input(text)) => {
            EDITING.with_borrow_mut(|editing| {
               if let Some(editing) = editing {
                  editing.draft = text;
               }
            });
         },
         (Hook::Field, UiEvent::Submit(text)) => {
            EDITING.with_borrow_mut(|editing| {
               if let Some(editing) = editing {
                  editing.draft = text;
               }
            });
            finish_editing().await;
         },
         (Hook::Replace, UiEvent::Press) => finish_editing().await,
         (Hook::Cancel, UiEvent::Press) => {
            if EDITING.take().is_some() {
               toast("Nothing changed");
            }
         },
         (_, UiEvent::Dismissed) => {
            EDITING.take();
         },
         _ => {},
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
      toast("Saved");
   }
}
