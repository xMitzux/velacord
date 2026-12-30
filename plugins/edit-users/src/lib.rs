use std::collections::BTreeMap;

use velacord_sdk::{
   Message,
   Spot,
   ToJson,
   Tree,
   Trouble,
   app,
   data::Kind,
   events,
   events::{
      Heard,
      Listener,
      Only,
   },
   menus,
   menus::{
      Entry,
      On,
      Row,
   },
   rest,
   rest::{
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen,
   screen::{
      Dialog,
      DialogSize,
      Shown,
   },
   store,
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

const NAMES_KEY: &str = "names";
const LETTERS_PER_NAME: usize = 32;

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
   _mounted: Shown,
}

struct Held {
   _action:  Entry,
   _gateway: Vec<Listener>,
   _rest:    Vec<rest::Watch>,
}

velacord_sdk::memory! {
   HELD: Option<Held>;
   NAMES: BTreeMap<u64, String>;
   EDITING: Option<Editing>;
}

fn name_for(user: u64) -> Option<String> {
   NAMES.with_borrow(|names| names.get(&user).cloned())
}

fn rename_user_object(holder: &Tree, key: &str, name: &str) {
   if let Some(user) = holder.field(key) {
      user.change("global_name", &name.to_json());
   }
}

fn rename_member_object(holder: &Tree, key: &str, name: &str) {
   if let Some(member) = holder
      .field(key)
      .filter(|member| member.sort() == Kind::Object)
   {
      member.change("nick", &name.to_json());
   }
}

fn user_id(holder: &Tree, key: &str) -> Option<u64> {
   holder.field(key)?.id("id")
}

fn rename_message(message: &Tree) {
   if let Some(name) = user_id(message, "author").and_then(name_for) {
      rename_user_object(message, "author", &name);
      rename_member_object(message, "member", &name);
   }
}

fn rename_profile(profile: &Tree) {
   if let Some(name) = user_id(profile, "user").and_then(name_for) {
      rename_user_object(profile, "user", &name);
      rename_member_object(profile, "guild_member", &name);
   }
}

fn node(tag: Hook, component: &Part) -> Result<Node, Trouble> {
   Node::new(tag.into(), component)
}

fn button(tag: Hook, label: &str, style: ButtonLook) -> Result<Node, Trouble> {
   node(tag, &Part::from(Button::new(label, style)))
}

fn show_editor(user: u64) -> Result<(), Trouble> {
   let current = name_for(user).unwrap_or_default();
   let stack = Stack::new(Gap::Small, Align::Stretch);
   let root = node(Hook::Part, &Part::Column(stack))?;
   let field = node(
      Hook::Field,
      &Part::Input(Input {
         text:       current.clone(),
         hint:       "Nickname only you can see".to_owned(),
         look:       InputLook::Normal,
         many_lines: false,
      }),
   )?;
   root.put(&field, None);
   let footer = node(Hook::Part, &Part::Row(stack))?;
   let save = button(Hook::Save, "Save nickname", ButtonLook::Main)?;
   let remove = button(Hook::Remove, "Remove nickname", ButtonLook::Danger)?;
   let cancel = button(Hook::Cancel, "Cancel", ButtonLook::Second)?;
   footer.put(&cancel, None);
   footer.put(&remove, None);
   footer.put(&save, None);
   let mounted = screen::open_dialog(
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
   if let Err(err) = show_editor(user) {
      app::warn(&format!("edit-users: {}", err.name()));
      screen::toast("The nickname editor could not be opened");
   }
}

fn save(draft: &str, user: u64) {
   let name = draft.trim();
   if name.is_empty() {
      screen::toast("Type a nickname first, or remove it instead");
      return;
   }
   let name = name.chars().take(LETTERS_PER_NAME).collect::<String>();
   NAMES.with_borrow_mut(|names| names.insert(user, name.clone()));
   if NAMES.with_borrow(|names| store::keep(NAMES_KEY, names)) {
      screen::toast(&format!(
         "Saved. You now see them as {name} in new messages."
      ));
   } else {
      screen::toast("The nickname could not be saved");
   }
   EDITING.take();
}

fn remove(user: u64) {
   let had = NAMES.with_borrow_mut(|names| names.remove(&user)).is_some();
   if !had {
      screen::toast("There was no local nickname to remove");
   } else if NAMES.with_borrow(|names| store::keep(NAMES_KEY, names)) {
      screen::toast("Local nickname removed");
   } else {
      screen::toast("The nickname could not be removed");
   }
   EDITING.take();
}

struct EditUsers;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Lets you give people a nickname that only you can see",
   version: "1.0.3",
   warning: "Saves the nicknames you give, with the IDs of the people, on this PC",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for EditUsers {
   async fn start() -> Result<(), String> {
      NAMES.set(store::load(NAMES_KEY).unwrap_or_default());
      let entry = Row::new("Set local nickname", "Pencil");
      let action =
         menus::add_somewhere(Hook::Row, On::Person, entry).map_err(|err| err.name().to_owned())?;
      let all = Only::ALL;
      let mut gateway = vec![
         events::listen_first(Hook::Messages, events::Event::MessageCreate, all)?,
         events::listen_first(Hook::Messages, events::Event::MessageUpdate, all)?,
      ];
      match events::listen_first(Hook::Member, events::Event::GuildMemberUpdate, all) {
         Ok(member) => gateway.push(member),
         Err(err) => app::note(&format!("edit-users: member updates: {}", err.name())),
      }
      let mut rest = [Endpoint::Messages, Endpoint::Message, Endpoint::Pins]
         .into_iter()
         .map(|api| rest::hold_answers(Hook::Messages, &Route::to(api).only(Method::Get)))
         .collect::<Vec<_>>();
      rest.push(rest::hold_answers(
         Hook::Profile,
         &Route::to(Endpoint::Profile).only(Method::Get),
      ));
      HELD.set(Some(Held {
         _action:  action,
         _gateway: gateway,
         _rest:    rest,
      }));
      Ok(())
   }

   fn passes(tag: Hook, payload: &Heard) -> bool {
      match tag {
         Hook::Messages => rename_message(payload),
         Hook::Member => {
            if let Some(name) = user_id(payload, "user").and_then(name_for) {
               payload.change("nick", &name.to_json());
            }
         },
         _ => {},
      }
      true
   }

   async fn held(tag: Hook, _request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if status != 200 || NAMES.with_borrow(BTreeMap::is_empty) {
         return None;
      }
      match (tag, body.sort()) {
         (Hook::Messages, Kind::List) => body.items().iter().for_each(rename_message),
         (Hook::Messages, Kind::Object) => rename_message(body),
         (Hook::Profile, Kind::Object) => rename_profile(body),
         _ => {},
      }
      None
   }

   async fn row_chosen(_tag: Hook, _child: Option<u32>, _target: On, id: u64) {
      start_editing(id);
   }

   async fn message_chosen(_tag: Hook, _child: Option<u32>, message: &Message) {
      match message.author() {
         Some(user) => start_editing(user),
         None => screen::toast("Nobody wrote this message, so there's no name to change"),
      }
   }

   async fn touched(tag: Hook, event: Touch, _place: Spot) {
      let user = EDITING.with_borrow(|editing| editing.as_ref().map(|editing| editing.user));
      let Some(user) = user else {
         return;
      };
      match (tag, event) {
         (Hook::Field, Touch::Typed(text)) => {
            EDITING.with_borrow_mut(|editing| {
               if let Some(editing) = editing {
                  editing.draft = text;
               }
            });
         },
         (Hook::Field, Touch::Entered(text)) => save(&text, user),
         (Hook::Save, Touch::Pressed) => {
            let draft = EDITING
               .with_borrow(|editing| editing.as_ref().map(|editing| editing.draft.clone()))
               .unwrap_or_default();
            save(&draft, user);
         },
         (Hook::Remove, Touch::Pressed) => remove(user),
         (Hook::Cancel, Touch::Pressed) => {
            EDITING.take();
            screen::toast("Nothing changed");
         },
         (_, Touch::Closed) => {
            EDITING.take();
         },
         _ => {},
      }
   }
}
