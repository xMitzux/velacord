mod cache;
mod kit;
mod rest;

use std::cell::RefCell;

use exports::velacord::plugin::ui_handler::Event;
use velacord::plugin::{
   discord::get,
   entities::Message,
   json::Value,
   log::{
      Level,
      write,
   },
   navigation::open_channel,
   types::Place,
   ui::{
      Icon,
      Action,
      ButtonStyle,
      Choice,
      Dialog,
      DialogSize,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Space,
      TextStyle,
      UiError,
      add_menu_action,
      add_message_action,
      copy,
      open_dialog,
      toast,
   },
};

use crate::{
   cache::{
      cell_text,
      first_row,
   },
   rest::{
      explain,
      word,
   },
};

const MENU: u32 = 1;
const DIALOG_ROOT: u32 = 10;
const COPY: u32 = 11;
const OPEN_CHANNEL: u32 = 12;

struct Rules {
   server:      String,
   guild:       u64,
   description: Option<String>,
   rules:       Vec<String>,
   channel:     Option<u64>,
}

struct Shown {
   _mounted: Mounted,
   _root:    Node,
   _footer:  Option<Node>,
   text:     String,
   guild:    u64,
   channel:  Option<u64>,
}

thread_local! {
   static ROW: RefCell<Option<Action>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

async fn screening(guild: u64) -> Result<(Option<String>, Vec<String>), String> {
   let path = format!("/guilds/{guild}/member-verification?with_guild=false");
   let response = get(path).await.map_err(|err| {
      write(Level::Warn, &format!("server-rules: {err:?}"));
      explain(&err, "the rules")
   })?;
   if response.status == 404 || response.status == 403 {
      return Ok((None, Vec::new()));
   }
   if response.status != 200 {
      write(Level::Warn, &format!("server-rules: answered {}", response.status));
      return Err("Couldn't load the rules right now".to_owned());
   }
   let Some(json) = Value::parse(&response.body) else {
      return Err("Couldn't read the rules".to_owned());
   };
   let description = word(&json, "description");
   let rules = json
      .get("form_fields")
      .map(|fields| fields.items())
      .unwrap_or_default()
      .iter()
      .filter(|field| word(field, "field_type").as_deref() == Some("TERMS"))
      .flat_map(|field| field.get("values").map(|values| values.items()).unwrap_or_default())
      .filter_map(|value| value.text())
      .map(|rule| rule.trim().to_owned())
      .filter(|rule| !rule.is_empty())
      .collect();
   Ok((description, rules))
}

async fn gather(guild: u64) -> Result<Rules, String> {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.properties.name'), \
       json_extract(CAST(v AS TEXT), '$.properties.rules_channel_id'), \
       json_extract(CAST(v AS TEXT), '$.properties.description') FROM guilds WHERE k = ? LIMIT 1",
      vec![format!("{guild:020}")],
   )
   .await;
   let server = cell_text(row.first()).unwrap_or_else(|| "this server".to_owned());
   let channel = cell_text(row.get(1)).and_then(|id| id.parse().ok());
   let about = cell_text(row.get(2));
   let (description, rules) = screening(guild).await?;
   Ok(Rules {
      server,
      guild,
      description: description.or(about),
      rules,
      channel,
   })
}

fn plain_text(rules: &Rules) -> String {
   let mut text = format!("Rules of {}", rules.server);
   for (index, rule) in rules.rules.iter().enumerate() {
      text.push_str(&format!("\n{}. {rule}", index + 1));
   }
   text
}

async fn show(guild: u64) {
   let rules = match gather(guild).await {
      Ok(rules) => rules,
      Err(reason) => {
         toast(&reason);
         return;
      },
   };
   if rules.rules.is_empty() && rules.channel.is_none() {
      toast("This server has no rules set up");
      return;
   }
   SHOWN.set(None);
   let shown = (|| {
      let root = kit::column(DIALOG_ROOT, Space::Md)?;
      if let Some(description) = &rules.description {
         kit::add(&root, kit::text(description, TextStyle::Muted));
      }
      let holder = kit::scroll()?;
      let list = kit::column(0, Space::Sm)?;
      if rules.rules.is_empty() {
         kit::add(
            &list,
            kit::text("This server keeps its rules in a channel instead of the join screen.", TextStyle::Body),
         );
      }
      for (index, rule) in rules.rules.iter().enumerate() {
         let line = kit::row(0, Space::Sm)?;
         kit::add(&line, kit::text(&format!("{}.", index + 1), TextStyle::Label));
         kit::add(&line, kit::text(rule, TextStyle::Body));
         list.insert(&line, None);
      }
      holder.insert(&list, None);
      root.insert(&holder, None);
      let footer = kit::row(0, Space::Sm)?;
      if rules.channel.is_some() {
         kit::add(&footer, kit::button(OPEN_CHANNEL, "Open the rules channel", ButtonStyle::Secondary));
      }
      if !rules.rules.is_empty() {
         kit::add(&footer, kit::button(COPY, "Copy the rules", ButtonStyle::Primary));
      }
      let mounted = open_dialog(
         &Dialog {
            title:    format!("Rules of {}", rules.server),
            subtitle: (!rules.rules.is_empty()).then(|| kit::count(rules.rules.len(), "rule", "rules")),
            size:     DialogSize::Medium,
         },
         &root,
         Some(&footer),
      )
      .ok()?;
      Some(Shown {
         _mounted: mounted,
         _root:    root,
         _footer:  Some(footer),
         text:     plain_text(&rules),
         guild:    rules.guild,
         channel:  rules.channel,
      })
   })();
   match shown {
      Some(shown) => SHOWN.set(Some(shown)),
      None => toast("Couldn't open the rules"),
   }
}

struct ServerRules;

#[velacord_sdk::plugin(
   grants: [gateway, discord_read, navigation],
   description: "Adds a Server rules row to the server menu that shows the rules you agreed to when joining, any time you need them",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ServerRules {
   async fn init() -> Result<(), String> {
      let entry = MenuAction {
         row:         Choice {
            label:  "Server rules".to_owned(),
            icon:   Some(Icon::Mana("BookCheck".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    Vec::new(),
      };
      let action = match add_menu_action(MENU, MenuTarget::Guild, &entry) {
         Err(UiError::NotOnThisPlatform) => {
            add_message_action(MENU, &MenuAction {
               conditional: true,
               ..entry
            })
         },
         placed => placed,
      }
      .map_err(|err| err.name().to_owned())?;
      ROW.set(Some(action));
      Ok(())
   }

   async fn menu_action(_tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      show(id).await;
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      message.guild().is_some()
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      match message.guild() {
         Some(guild) => show(guild).await,
         None => toast("This message is not in a server"),
      }
   }

   async fn ui_event(tag: u32, event: Event, _place: Place) {
      match (tag, event) {
         (DIALOG_ROOT, Event::Dismissed) => SHOWN.set(None),
         (COPY, Event::Press) => {
            if let Some(text) = SHOWN.with_borrow(|shown| shown.as_ref().map(|shown| shown.text.clone())) {
               copy(&text);
               toast("Rules copied");
            }
         },
         (OPEN_CHANNEL, Event::Press) => {
            let target = SHOWN.with_borrow(|shown| shown.as_ref().and_then(|shown| Some((shown.guild, shown.channel?))));
            if let Some((guild, channel)) = target {
               SHOWN.set(None);
               if open_channel(Some(guild), channel).is_err() {
                  toast("Couldn't open the rules channel");
               }
            }
         },
         _ => {},
      }
   }
}
