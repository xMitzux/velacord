use std::{
   cell::RefCell,
   collections::HashMap,
};

use exports::velacord::plugin::{
   rewrite_handler::Verdict,
   ui_handler::Event,
};
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Response,
      Route,
   },
   discord_write::intercept_responses,
   entities::{
      Body,
      Message,
   },
   gateway::{
      Filter,
      Payload,
      Subscription,
   },
   json::{
      Kind,
      Value,
   },
   log::{
      Level,
      write,
   },
   rewrite::{
      intercept,
      set_raw_json,
   },
   storage,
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
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Space,
      Stack,
      UiError,
      add_menu_action,
      add_message_action,
      open_dialog,
      toast,
   },
};
use velacord_sdk::{
   Api,
   Event as GatewayEvent,
};

const NAMES_KEY: &str = "names";
const LONGEST_NAME: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Row,
   Part,
   Field,
   Save,
   Remove,
   Cancel,
   Messages,
   Member,
   Profile,
}

struct Editing {
   user:     u64,
   draft:    String,
   _nodes:   Vec<Node>,
   _mounted: Mounted,
}

struct Held {
   _action:  Action,
   _gateway: Vec<Subscription>,
   _rest:    Vec<Interceptor>,
}

thread_local! {
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
   static NAMES: RefCell<HashMap<u64, String>> = RefCell::new(HashMap::new());
   static EDITING: RefCell<Option<Editing>> = const { RefCell::new(None) };
}

fn quoted(text: &str) -> String {
   let mut out = String::with_capacity(text.len() + 2);
   out.push('"');
   for character in text.chars() {
      match character {
         '"' => out.push_str("\\\""),
         '\\' => out.push_str("\\\\"),
         '\n' => out.push_str("\\n"),
         '\r' => out.push_str("\\r"),
         '\t' => out.push_str("\\t"),
         control if u32::from(control) < 0x20 => {
            out.push_str(&format!("\\u{:04x}", u32::from(control)));
         },
         other => out.push(other),
      }
   }
   out.push('"');
   out
}

fn load_names() {
   let Some(text) = storage::get(NAMES_KEY) else {
      return;
   };
   let Some(saved) = Value::parse(&text) else {
      write(Level::Warn, "edit-users: saved names could not be read");
      return;
   };
   let names = saved
      .entries()
      .into_iter()
      .filter_map(|(id, name)| Some((id.parse().ok()?, name.text()?)))
      .collect();
   NAMES.set(names);
}

fn save_names() -> bool {
   let text = NAMES.with_borrow(|names| {
      let fields = names
         .iter()
         .map(|(id, name)| format!("{}:{}", quoted(&id.to_string()), quoted(name)))
         .collect::<Vec<_>>();
      format!("{{{}}}", fields.join(","))
   });
   match storage::set(NAMES_KEY, &text) {
      Ok(()) => true,
      Err(err) => {
         write(Level::Warn, &format!("edit-users: saving names: {}", err.name()));
         false
      },
   }
}

fn name_for(user: u64) -> Option<String> {
   NAMES.with_borrow(|names| names.get(&user).cloned())
}

fn rename_user_object(holder: &Value, key: &str, name: &str) -> bool {
   let Some(user) = holder.get(key) else {
      return false;
   };
   user.set("global_name", &quoted(name)) && holder.set(key, &user.to_text())
}

fn rename_member_object(holder: &Value, key: &str, name: &str) -> bool {
   let Some(member) = holder.get(key).filter(|member| member.kind() == Kind::Object) else {
      return false;
   };
   member.set("nick", &quoted(name)) && holder.set(key, &member.to_text())
}

fn user_id(holder: &Value, key: &str) -> Option<u64> {
   holder.get(key)?.get("id")?.unsigned()
}

fn rename_message(message: &Value) -> bool {
   let Some(name) = user_id(message, "author").and_then(name_for) else {
      return false;
   };
   let author = rename_user_object(message, "author", &name);
   let member = rename_member_object(message, "member", &name);
   author || member
}

fn rename_profile(profile: &Value) -> bool {
   let Some(name) = user_id(profile, "user").and_then(name_for) else {
      return false;
   };
   let user = rename_user_object(profile, "user", &name);
   let member = rename_member_object(profile, "guild_member", &name);
   user || member
}

fn rename_list(list: &Value) -> Option<String> {
   let messages = list.items();
   let mut changed = false;
   for message in &messages {
      changed |= rename_message(message);
   }
   changed.then(|| {
      let joined = messages.iter().map(Value::to_text).collect::<Vec<_>>().join(",");
      format!("[{joined}]")
   })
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

fn open_editor(user: u64) -> Result<(), UiError> {
   let current = name_for(user).unwrap_or_default();
   let stack = Stack {
      gap:   Space::Sm,
      align: Align::Stretch,
      wrap:  false,
   };
   let root = node(Hook::Part, &Component::Column(stack))?;
   let field = node(Hook::Field, &Component::Input(Input {
      initial:     current.clone(),
      placeholder: "Nickname only you can see".to_owned(),
      style:       InputStyle::Plain,
      multiline:   false,
   }))?;
   root.insert(&field, None);
   let footer = node(Hook::Part, &Component::Row(stack))?;
   let save = button(Hook::Save, "Save nickname", ButtonStyle::Primary)?;
   let remove = button(Hook::Remove, "Remove nickname", ButtonStyle::Danger)?;
   let cancel = button(Hook::Cancel, "Cancel", ButtonStyle::Secondary)?;
   footer.insert(&cancel, None);
   footer.insert(&remove, None);
   footer.insert(&save, None);
   let mounted = open_dialog(
      &Dialog {
         title:    "Local nickname".to_owned(),
         subtitle: Some(
            "Only you see this name. It shows on new messages and on their profile.".to_owned(),
         ),
         size:     DialogSize::Small,
      },
      &root,
      Some(&footer),
   )?;
   EDITING.set(Some(Editing {
      user,
      draft: current,
      _nodes: vec![root, field, footer, save, remove, cancel],
      _mounted: mounted,
   }));
   Ok(())
}

fn start_editing(user: u64) {
   if let Err(err) = open_editor(user) {
      write(Level::Warn, &format!("edit-users: {}", err.name()));
      toast("The nickname editor could not be opened");
   }
}

fn save(draft: &str, user: u64) {
   let name = draft.trim();
   if name.is_empty() {
      toast("Type a nickname first, or remove it instead");
      return;
   }
   let name = name.chars().take(LONGEST_NAME).collect::<String>();
   NAMES.with_borrow_mut(|names| names.insert(user, name.clone()));
   if save_names() {
      toast(&format!("Saved. You now see them as {name} in new messages."));
   } else {
      toast("The nickname could not be saved");
   }
   EDITING.take();
}

fn remove(user: u64) {
   let had = NAMES.with_borrow_mut(|names| names.remove(&user)).is_some();
   if !had {
      toast("There was no local nickname to remove");
   } else if save_names() {
      toast("Local nickname removed");
   } else {
      toast("The nickname could not be removed");
   }
   EDITING.take();
}

struct EditUsers;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [rewrite, discord_write],
   description: "Lets you give people a nickname that only you can see",
   version: "1.0.2",
   warning: "Saves the nicknames you give, with the IDs of the people, on this PC",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for EditUsers {
   async fn init() -> Result<(), String> {
      load_names();
      let entry = MenuAction {
         row:         Choice {
            label:  "Set local nickname".to_owned(),
            icon:   Some(Icon::Mana("Pencil".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    Vec::new(),
      };
      let action = match add_menu_action(Hook::Row.into(), MenuTarget::User, &entry) {
         Err(UiError::NotOnThisPlatform) => add_message_action(Hook::Row.into(), &entry),
         placed => placed,
      }
      .map_err(|err| err.name().to_owned())?;
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut gateway = vec![
         intercept(Hook::Messages.into(), GatewayEvent::MessageCreate.name(), all)?,
         intercept(Hook::Messages.into(), GatewayEvent::MessageUpdate.name(), all)?,
      ];
      match intercept(Hook::Member.into(), GatewayEvent::GuildMemberUpdate.name(), all) {
         Ok(member) => gateway.push(member),
         Err(err) => write(Level::Info, &format!("edit-users: member updates: {}", err.name())),
      }
      let mut rest = [Api::Messages, Api::Message, Api::Pins]
         .into_iter()
         .map(|api| {
            intercept_responses(Hook::Messages.into(), &Route {
               method:   Some(Method::Get),
               endpoint: api.into(),
            })
         })
         .collect::<Vec<_>>();
      rest.push(intercept_responses(Hook::Profile.into(), &Route {
         method:   Some(Method::Get),
         endpoint: Api::Profile.into(),
      }));
      HELD.set(Some(Held {
         _action:  action,
         _gateway: gateway,
         _rest:    rest,
      }));
      Ok(())
   }

   fn rewrite(tag: Hook, payload: &Payload) -> Verdict {
      let json = payload.json();
      let changed = match tag {
         Hook::Messages => rename_message(&json),
         Hook::Member => {
            user_id(&json, "user")
               .and_then(name_for)
               .is_some_and(|name| json.set("nick", &quoted(&name)))
         },
         _ => false,
      };
      if changed
         && let Err(err) = set_raw_json(payload, &json.to_text())
      {
         write(Level::Warn, &format!("edit-users: a name was not changed: {err:?}"));
      }
      Verdict::Keep
   }

   async fn discord_rewrite_response(
      tag: Hook,
      _request: Request,
      status: u16,
      body: &Body,
   ) -> Option<Response> {
      if status != 200 || NAMES.with_borrow(HashMap::is_empty) {
         return None;
      }
      let json = body.json()?;
      let renamed = match (tag, json.kind()) {
         (Hook::Messages, Kind::Array) => rename_list(&json)?,
         (Hook::Messages, Kind::Object) => rename_message(&json).then(|| json.to_text())?,
         (Hook::Profile, Kind::Object) => rename_profile(&json).then(|| json.to_text())?,
         _ => return None,
      };
      Some(Response {
         status,
         body: renamed,
      })
   }

   async fn menu_action(_tag: Hook, _child: Option<u32>, _target: MenuTarget, id: u64) {
      start_editing(id);
   }

   async fn message_action(_tag: Hook, _child: Option<u32>, message: &Message) {
      match message.author().and_then(|author| author.id()) {
         Some(user) => start_editing(user),
         None => toast("This message has no author to rename"),
      }
   }

   async fn ui_event(tag: Hook, event: Event, _place: Place) {
      let user = EDITING.with_borrow(|editing| editing.as_ref().map(|editing| editing.user));
      let Some(user) = user else {
         return;
      };
      match (tag, event) {
         (Hook::Field, Event::Input(text)) => {
            EDITING.with_borrow_mut(|editing| {
               if let Some(editing) = editing {
                  editing.draft = text;
               }
            });
         },
         (Hook::Field, Event::Submit(text)) => save(&text, user),
         (Hook::Save, Event::Press) => {
            let draft = EDITING
               .with_borrow(|editing| editing.as_ref().map(|editing| editing.draft.clone()))
               .unwrap_or_default();
            save(&draft, user);
         },
         (Hook::Remove, Event::Press) => remove(user),
         (Hook::Cancel, Event::Press) => {
            EDITING.take();
            toast("Nothing changed");
         },
         (_, Event::Dismissed) => {
            EDITING.take();
         },
         _ => {},
      }
   }
}
