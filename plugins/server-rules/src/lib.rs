mod cache;
mod rest;
use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Message,
   Spot,
   Trouble,
   app,
   build,
   menus::{
      self,
      Choice,
      Entry,
      Menu,
      On,
      Row,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
   },
   travel,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
   wording,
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
   _mounted: screen::Shown,
   _root:    Node,
   _footer:  Option<Node>,
   text:     String,
   guild:    u64,
   channel:  Option<u64>,
}

thread_local! {
   static ROW: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

async fn screening(guild: u64) -> Result<(Option<String>, Vec<String>), String> {
   let path = format!("/guilds/{guild}/member-verification?with_guild=false");
   let response = velacord_sdk::rest::get(path).await.map_err(|err| {
      app::warn(&format!("server-rules: {err:?}"));
      explain(&err, "the rules")
   })?;
   if response.status == 404 || response.status == 403 {
      return Ok((None, Vec::new()));
   }
   if response.status != 200 {
      app::warn(&format!("server-rules: answered {}", response.status));
      return Err("Couldn't load the rules right now".to_owned());
   }
   let Some(json) = response.body.tree() else {
      return Err("Couldn't read the rules".to_owned());
   };
   let description = word(&json, "description");
   let rules = json
      .list("form_fields")
      .iter()
      .filter(|field| word(field, "field_type").as_deref() == Some("TERMS"))
      .flat_map(|field| field.list("values"))
      .filter_map(|value| value.as_text())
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
         screen::toast(&reason);
         return;
      },
   };
   if rules.rules.is_empty() && rules.channel.is_none() {
      screen::toast("This server has no rules set up");
      return;
   }
   SHOWN.set(None);
   let shown = (|| {
      let root = build::column(DIALOG_ROOT, Gap::Medium)?;
      if let Some(description) = &rules.description {
         build::add(&root, build::text(description, Lettering::Quiet));
      }
      let holder = build::scroll()?;
      let list = build::column(0, Gap::Small)?;
      if rules.rules.is_empty() {
         build::add(
            &list,
            build::text(
               "This server keeps its rules in a channel instead of the join screen.",
               Lettering::Normal,
            ),
         );
      }
      for (index, rule) in rules.rules.iter().enumerate() {
         let line = build::row(0, Gap::Small)?;
         build::add(
            &line,
            build::text(&format!("{}.", index + 1), Lettering::Label),
         );
         build::add(&line, build::text(rule, Lettering::Normal));
         list.put(&line, None);
      }
      holder.put(&list, None);
      root.put(&holder, None);
      let footer = build::row(0, Gap::Small)?;
      if rules.channel.is_some() {
         build::add(
            &footer,
            build::button(OPEN_CHANNEL, "Open the rules channel", ButtonLook::Second),
         );
      }
      if !rules.rules.is_empty() {
         build::add(
            &footer,
            build::button(COPY, "Copy the rules", ButtonLook::Main),
         );
      }
      let mounted = screen::open_dialog(
         &Dialog {
            title:    format!("Rules of {}", rules.server),
            subtitle: (!rules.rules.is_empty())
               .then(|| wording::count(rules.rules.len(), "rule", "rules")),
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
      None => screen::toast("Couldn't open the rules"),
   }
}

struct ServerRules;

#[velacord_sdk::plugin(
   description: "Adds a Server rules row to the server menu that shows the rules you agreed to when joining, any time you need them",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ServerRules {
   async fn start() -> Result<(), String> {
      let entry = Row {
         face:       Choice {
            label:  "Server rules".to_owned(),
            icon:   Some(Icon::Named("BookCheck".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   Vec::new(),
      };
      let action = match menus::add(MENU, On::Guild, &entry) {
         Err(Trouble::OtherSystem) => {
            menus::add(MENU, Menu::Message, &Row {
               asks_first: true,
               ..entry
            })
         },
         placed => placed,
      }
      .map_err(|err| err.name().to_owned())?;
      ROW.set(Some(action));
      Ok(())
   }

   async fn row_chosen(_tag: u32, _child: Option<u32>, _target: On, id: u64) {
      show(id).await;
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      message.guild().is_some()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      match message.guild() {
         Some(guild) => show(guild).await,
         None => screen::toast("This message is not in a server"),
      }
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      match (tag, event) {
         (DIALOG_ROOT, Touch::Closed) => SHOWN.set(None),
         (COPY, Touch::Pressed) => {
            if let Some(text) =
               SHOWN.with_borrow(|shown| shown.as_ref().map(|shown| shown.text.clone()))
            {
               screen::copy(&text);
               screen::toast("Rules copied");
            }
         },
         (OPEN_CHANNEL, Touch::Pressed) => {
            let target = SHOWN.with_borrow(|shown| {
               shown
                  .as_ref()
                  .and_then(|shown| Some((shown.guild, shown.channel?)))
            });
            if let Some((guild, channel)) = target {
               SHOWN.set(None);
               if travel::to_channel(Some(guild), channel).is_err() {
                  screen::toast("Couldn't open the rules channel");
               }
            }
         },
         _ => {},
      }
   }
}
