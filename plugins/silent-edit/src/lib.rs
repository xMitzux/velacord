use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Tree,
   Trouble,
   app,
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
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      Row,
   },
   past::{
      self,
      Cell,
   },
   rest::{
      self,
      Method,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
   },
   view::{
      self,
      Align,
      Button,
      ButtonLook,
      Gap,
      Input,
      InputLook,
      Node,
      Part,
      Stack,
   },
};

const SUPPRESS_NOTIFICATIONS: u64 = 1 << 12;
const DELETE_DELAY_MS: u32 = 400;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "silent",
      title = "Send without a notification",
      about = "The new message doesn't ping anyone again",
      usual = true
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
   _mounted: Shown,
}

#[derive(Default)]
struct State {
   last:    HashMap<u64, Original>,
   hooks:   Vec<Listener>,
   action:  Option<Entry>,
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
   let mut out = String::from("\"");
   let mut rest = text;
   while let Some(at) = rest.find(|letter: char| letter < ' ' || matches!(letter, '"' | '\\')) {
      let (plain, special) = rest.split_at(at);
      out += plain;
      out += &match special.as_bytes()[0] {
         byte @ (b'"' | b'\\') => format!("\\{}", char::from(byte)),
         b'\n' => "\\n".to_owned(),
         byte => format!("\\u{byte:04x}"),
      };
      rest = &special[1..];
   }
   out + rest + "\""
}

fn id_of(value: Option<Tree>) -> Option<u64> {
   let value = value?;
   value
      .as_text()
      .and_then(|text| text.parse().ok())
      .or_else(|| value.as_id())
}

fn own(message: &Message) -> bool {
   let me = app::me();
   me.is_some() && message.author() == me
}

fn original_of(message: &Message) -> Option<Original> {
   Some(Original {
      id:         message.id("id")?,
      channel:    message.channel()?,
      reply_to:   message.replies_to(),
      reply_ping: message.pings_on_reply(),
   })
}

async fn last_in_store(channel: u64, me: u64) -> Option<Original> {
   let rows = past::ask(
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
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok()?,
      _ => return None,
   };
   let message = Tree::parse(&text)?;
   let reference = message.at("message_reference");
   let reply_to = reference.and_then(|reference| id_of(reference.at("message_id")));
   Some(Original {
      id: id_of(message.at("id"))?,
      channel,
      reply_to,
      reply_ping: false,
   })
}

fn body(original: &Original, text: &str) -> String {
   let flags = if silent_on() {
      SUPPRESS_NOTIFICATIONS
   } else {
      0
   };
   let reference = original
      .reply_to
      .map(|reply| {
         format!(
            r#","message_reference":{{"message_id":"{reply}","channel_id":"{}","fail_if_not_exists":false}},"allowed_mentions":{{"parse":["users","roles","everyone"],"replied_user":{}}}"#,
            original.channel, original.reply_ping
         )
      })
      .unwrap_or_default();
   format!(
      r#"{{"content":{},"flags":{flags}{reference}}}"#,
      quoted(text)
   )
}

enum Failure {
   NotSent,
   NotDeleted,
}

async fn replace(original: &Original, text: &str) -> Result<(), Failure> {
   let sent = rest::send(
      Method::Post,
      format!("/channels/{}/messages", original.channel),
      Some(body(original, text)),
   )
   .await;
   match sent {
      Ok(response) if (200..300).contains(&response.status) => {},
      Ok(response) => {
         app::warn(&format!(
            "silent-edit: sending answered HTTP {}",
            response.status
         ));
         return Err(Failure::NotSent);
      },
      Err(err) => {
         app::warn(&format!("silent-edit: sending failed: {err:?}"));
         return Err(Failure::NotSent);
      },
   }
   app::sleep(DELETE_DELAY_MS).await;
   let deleted = rest::send(
      Method::Delete,
      format!("/channels/{}/messages/{}", original.channel, original.id),
      None,
   )
   .await;
   match deleted {
      Ok(response) if (200..300).contains(&response.status) || response.status == 404 => Ok(()),
      Ok(response) => {
         app::warn(&format!(
            "silent-edit: deleting answered HTTP {}",
            response.status
         ));
         Err(Failure::NotDeleted)
      },
      Err(err) => {
         app::warn(&format!("silent-edit: deleting failed: {err:?}"));
         Err(Failure::NotDeleted)
      },
   }
}

async fn replace_and_tell(original: Original, text: &str) {
   STATE.with_borrow_mut(|state| {
      if state
         .last
         .get(&original.channel)
         .is_some_and(|last| last.id == original.id)
      {
         state.last.remove(&original.channel);
      }
   });
   match replace(&original, text).await {
      Ok(()) => screen::toast("Message replaced without the edited tag"),
      Err(Failure::NotSent) => {
         screen::toast("Couldn't send the new message, so your old one stays")
      },
      Err(Failure::NotDeleted) => {
         screen::toast("Sent the new message, but couldn't delete the old one")
      },
   }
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

fn open_editor(original: Original, current: String) -> Result<(), Trouble> {
   let stack = |align| {
      Stack {
         gap: Gap::Small,
         align,
         wraps: false,
      }
   };
   let root = node(Hook::Part, &Part::Column(stack(Align::Stretch)))?;
   let field = node(
      Hook::Field,
      &Part::Input(Input {
         text:       current.clone(),
         hint:       "The new text for this message".to_owned(),
         look:       InputLook::Normal,
         many_lines: true,
      }),
   )?;
   root.put(&field, None);
   let footer = node(Hook::Part, &Part::Row(stack(Align::End)))?;
   let cancel = button(Hook::Cancel, "Cancel", ButtonLook::Second)?;
   let save = button(Hook::Replace, "Replace message", ButtonLook::Main)?;
   footer.put(&cancel, None);
   footer.put(&save, None);
   let mounted = screen::open_dialog(
      &Dialog {
         title:    "Edit without the edited tag".to_owned(),
         subtitle: Some(
            "Your message is sent again with this text and the old one is deleted.".to_owned(),
         ),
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
      screen::toast("Type some text first");
      return;
   }
   replace_and_tell(editing.original, &text).await;
}

fn shape() -> Form {
   Form::Fields(vec![Field {
      name: "text".to_owned(),
      about: "The new text for your last message here".to_owned(),
      takes: Takes::Text,
      needed: true,
      longest: Some(2000),
      ..Default::default()
   }])
}

struct SilentEdit;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Changes your last message without the edited tag by sending it again as new text and deleting the old one. Attachments, reactions and pins of the old message are lost",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for SilentEdit {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let hooks = [
         (Hook::Created, Event::MessageCreate),
         (Hook::Deleted, Event::MessageDelete),
      ]
      .into_iter()
      .filter_map(|(hook, event)| {
         events::listen(hook, event, all)
            .inspect_err(|err| {
               app::note(&format!(
                  "silent-edit: {} not tracked: {err:?}",
                  event.name()
               ))
            })
            .ok()
      })
      .collect();
      let command = commands::add(
         Hook::Command,
         "silentedit",
         "Replaces your last message here without the edited tag",
         None,
         &shape(),
      )
      .inspect_err(|err| app::note(&format!("silent-edit: no command: {err:?}")))
      .ok();
      let action = menus::add(Hook::Action, Menu::Message, &Row {
         face:       Choice {
            label:  "Edit without edited tag".to_owned(),
            icon:   Some(Icon::Named("Pencil".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
      })
      .inspect_err(|err| app::note(&format!("silent-edit: no message action: {}", err.name())))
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

   async fn heard(tag: Hook, payload: &Heard) {
      match tag {
         Hook::Created => {
            let Some(me) = app::me() else {
               return;
            };
            if payload.author() != Some(me) {
               return;
            }
            let Some(original) = payload.message().and_then(original_of) else {
               return;
            };
            STATE.with_borrow_mut(|state| {
               state.last.insert(original.channel, original);
            });
         },
         Hook::Deleted => {
            let (Some(id), Some(channel)) = (payload.id("id"), payload.channel()) else {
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

   async fn run(_tag: Hook, invocation: Call) -> commands::Answer {
      let place = invocation.spot;
      let Some(channel) = place.channel else {
         screen::toast("Open a chat first");
         return commands::Answer::Nothing;
      };
      let text = invocation.given.into_iter().find_map(|argument| {
         match argument.1 {
            Given::Text(text) => Some(text),
            _ => None,
         }
      });
      let Some(text) = text
         .map(|text| text.trim().to_owned())
         .filter(|text| !text.is_empty())
      else {
         screen::toast("Type the new text after /silentedit");
         return commands::Answer::Nothing;
      };
      let tracked = STATE.with_borrow(|state| state.last.get(&channel).cloned());
      let found = match tracked {
         Some(found) => Some(found),
         None => {
            match app::me() {
               Some(me) => last_in_store(channel, me).await,
               None => None,
            }
         },
      };
      let Some(original) = found else {
         screen::toast("Couldn't find a message of yours here to replace");
         return commands::Answer::Nothing;
      };
      replace_and_tell(original, &text).await;
      commands::Answer::Nothing
   }

   fn message_fits(_tag: Hook, message: &Message) -> bool {
      own(message)
   }

   async fn message_chosen(_tag: Hook, _child: Option<u32>, message: &Message) {
      if !own(message) {
         screen::toast("You can only do this with your own messages");
         return;
      }
      let Some(original) = original_of(message) else {
         screen::toast("Couldn't read this message");
         return;
      };
      let current = message.content().unwrap_or_default();
      if let Err(err) = open_editor(original, current) {
         app::warn(&format!("silent-edit: no editor: {}", err.name()));
         screen::toast("Couldn't open the editor. Use /silentedit instead");
      }
   }

   async fn touched(tag: Hook, event: view::Touch, _place: Spot) {
      match (tag, event) {
         (Hook::Field, view::Touch::Typed(text)) => {
            EDITING.with_borrow_mut(|editing| {
               if let Some(editing) = editing {
                  editing.draft = text;
               }
            });
         },
         (Hook::Field, view::Touch::Entered(text)) => {
            EDITING.with_borrow_mut(|editing| {
               if let Some(editing) = editing {
                  editing.draft = text;
               }
            });
            finish_editing().await;
         },
         (Hook::Replace, view::Touch::Pressed) => finish_editing().await,
         (Hook::Cancel, view::Touch::Pressed) => {
            if EDITING.take().is_some() {
               screen::toast("Nothing changed");
            }
         },
         (_, view::Touch::Closed) => {
            EDITING.take();
         },
         _ => {},
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      OPTIONS.set(Some(options));
      screen::toast("Saved");
   }
}
