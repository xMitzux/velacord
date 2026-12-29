use std::cell::RefCell;

use velacord_sdk::{
   app,
   commands::{
      self,
      Branch,
      Call,
      Command,
      Field,
      Form,
      Given,
      Step,
      Takes,
   },
   store,
};

const TAGS_KEY: &str = "tags";
const MANAGE: u32 = 0;
const EPHEMERAL: &str = "ephemeral";

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Saved {
   name:    String,
   message: String,
}

#[derive(Default)]
struct State {
   manage:   Option<Command>,
   tags:     Vec<Saved>,
   commands: Vec<Command>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

struct Placeholder {
   name:    String,
   default: Option<String>,
}

impl Placeholder {
   fn parse(inner: &str) -> Option<Self> {
      let (name, default) = match inner.split_once('=') {
         Some((name, default)) => (name, Some(default.trim().to_owned())),
         None => (inner, None),
      };
      let name = name.trim().to_lowercase();
      (!name.is_empty()).then_some(Self { name, default })
   }
}

fn fill(message: &str, mut fill: impl FnMut(&Placeholder) -> Option<String>) -> String {
   let mut out = String::with_capacity(message.len());
   let mut rest = message;
   while let Some(open) = rest.find("{{") {
      let after = &rest[open + 2..];
      let Some(close) = after.find("}}") else {
         break;
      };
      out.push_str(&rest[..open]);
      match Placeholder::parse(&after[..close]).and_then(|placeholder| fill(&placeholder)) {
         Some(text) => out.push_str(&text),
         None => out.push_str(&rest[open..open + close + 4]),
      }
      rest = &after[close + 2..];
   }
   out.push_str(rest);
   out
}

fn parameters(message: &str) -> Vec<Field> {
   let mut found: Vec<Placeholder> = Vec::new();
   fill(message, |placeholder| {
      if placeholder.name != EPHEMERAL && found.iter().all(|other| other.name != placeholder.name) {
         found.push(Placeholder {
            name:    placeholder.name.clone(),
            default: placeholder.default.clone(),
         });
      }
      None
   });
   found.sort_by_key(|placeholder| placeholder.default.is_some());
   let mut parameters: Vec<Field> = found
      .into_iter()
      .map(|placeholder| {
         Field {
            about: placeholder.name.clone(),
            name: placeholder.name,
            takes: Takes::Text,
            needed: placeholder.default.is_none(),
            ..Field::default()
         }
      })
      .collect();
   parameters.push(Field {
      name: EPHEMERAL.to_owned(),
      about: "Show the text only to you instead of sending it".to_owned(),
      takes: Takes::Truth,
      needed: false,
      ..Field::default()
   });
   parameters
}

fn response(message: &str, arguments: &[(String, Given)]) -> String {
   fill(message, |placeholder| {
      let given = arguments.iter().find_map(|argument| {
         match &argument.1 {
            Given::Text(text) if argument.0 == placeholder.name => Some(text.clone()),
            _ => None,
         }
      });
      given.or_else(|| placeholder.default.clone())
   })
   .replace("\\n", "\n")
}

fn valid_name(name: &str) -> bool {
   (1..=32).contains(&name.chars().count())
      && name
         .chars()
         .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

fn save(tags: &[Saved]) {
   if let Err(err) = store::save(TAGS_KEY, &tags.to_vec()) {
      app::warn(&format!("the tags were not saved: {err:?}"));
   }
}

fn declare_tags(state: &mut State) {
   state.commands.clear();
   let mut tagged = MANAGE;
   for tag in &state.tags {
      tagged += 1;
      match commands::add(
         tagged,
         &tag.name,
         &tag.name,
         None,
         &Form::Fields(parameters(&tag.message)),
      ) {
         Ok(command) => state.commands.push(command),
         Err(err) => app::warn(&format!("/{} was not declared: {err:?}", tag.name)),
      }
   }
}

fn manage_shape() -> Form {
   let text = |name: &str, description: &str| {
      Field {
         name: name.to_owned(),
         about: description.to_owned(),
         takes: Takes::Text,
         needed: true,
         ..Default::default()
      }
   };
   let leaf = |name: &str, description: &str, options| {
      Branch::Step(Step {
         name:   name.to_owned(),
         about:  description.to_owned(),
         fields: options,
      })
   };
   Form::Branches(vec![
      leaf("create", "Save a text as your own command", vec![
         text("tag-name", "What you type after the slash"),
         text(
            "message",
            "What it sends: {{name}} and {{name=default}} become parameters, \\n a new line",
         ),
      ]),
      leaf("list", "Show the commands you made", Vec::new()),
      leaf("delete", "Delete one of your commands", vec![text(
         "tag-name",
         "The command to delete",
      )]),
   ])
}

fn option(invocation: &Call, name: &str) -> Option<String> {
   invocation.given.iter().find_map(|argument| {
      match &argument.1 {
         Given::Text(text) if argument.0 == name => Some(text.trim().to_owned()),
         _ => None,
      }
   })
}

fn create(state: &mut State, name: String, message: String) -> String {
   if !valid_name(&name) {
      return "A name can have 1 to 32 characters: small letters, digits, `-` and `_`.".to_owned();
   }
   if name == "tags" || state.tags.iter().any(|tag| tag.name == name) {
      return format!("`/{name}` is already taken. Pick another name or delete the old one first.");
   }
   if message.is_empty() {
      return "Write the text for your command into `message`.".to_owned();
   }
   state.tags.push(Saved {
      name: name.clone(),
      message,
   });
   save(&state.tags);
   declare_tags(state);
   format!("Saved. Type `/{name}` to send it.")
}

fn list(state: &State) -> String {
   if state.tags.is_empty() {
      return "You have no commands yet. Make your first one with `/tags create`.".to_owned();
   }
   state
      .tags
      .iter()
      .map(|tag| {
         let short: String = tag.message.chars().take(72).collect();
         let more = if tag.message.chars().count() > 72 {
            "..."
         } else {
            ""
         };
         format!("`{}`: {}{more}", tag.name, short.replace("\\n", " "))
      })
      .collect::<Vec<_>>()
      .join("\n")
}

fn delete(state: &mut State, name: &str) -> String {
   let before = state.tags.len();
   state.tags.retain(|tag| tag.name != name);
   if state.tags.len() == before {
      return format!("You have no command called `/{name}`. `/tags list` shows them all.");
   }
   save(&state.tags);
   declare_tags(state);
   format!("`/{name}` is deleted.")
}

fn answer(tag: u32, arguments: &[(String, Given)]) -> commands::Answer {
   let message = STATE.with_borrow(|state| {
      let index = usize::try_from(tag.checked_sub(MANAGE + 1)?).ok()?;
      Some(state.tags.get(index)?.message.clone())
   });
   let Some(message) = message else {
      return commands::Answer::Nothing;
   };
   let ephemeral = arguments
      .iter()
      .any(|argument| argument.0 == EPHEMERAL && matches!(argument.1, Given::Truth(true)));
   let text = response(&message, arguments);
   if ephemeral {
      commands::Answer::Reply(text)
   } else {
      commands::Answer::Send(text)
   }
}

struct CustomCommands;

#[velacord_sdk::plugin(
   description: "Saves texts you use often and sends them with your own slash commands",
   version: "1.0.2",
   warning: "Saves the commands you create on this PC",
   author: "Velacord",
)]
impl Plugin for CustomCommands {
   async fn start() -> Result<(), String> {
      let manage = commands::add(
         MANAGE,
         "tags",
         "Make, list and delete your own commands",
         None,
         &manage_shape(),
      )
      .map_err(|err| format!("/tags was not declared: {err:?}"))?;
      let tags = store::load::<Vec<Saved>>(TAGS_KEY).unwrap_or_default();
      STATE.with_borrow_mut(|state| {
         state.manage = Some(manage);
         state.tags = tags;
         declare_tags(state);
      });
      Ok(())
   }

   async fn run(tag: u32, invocation: Call) -> commands::Answer {
      if tag != MANAGE {
         return answer(tag, &invocation.given);
      }
      let reply = STATE.with_borrow_mut(|state| {
         match invocation.path.first().map(String::as_str) {
            Some("create") => {
               create(
                  state,
                  option(&invocation, "tag-name").unwrap_or_default(),
                  option(&invocation, "message").unwrap_or_default(),
               )
            },
            Some("list") => list(state),
            Some("delete") => delete(state, &option(&invocation, "tag-name").unwrap_or_default()),
            _ => "Use `/tags create`, `/tags list` or `/tags delete`.".to_owned(),
         }
      });
      commands::Answer::Reply(reply)
   }
}
