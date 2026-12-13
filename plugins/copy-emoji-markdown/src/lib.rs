use std::cell::RefCell;

use velacord::plugin::{
   entities::Message,
   types::Icon,
   ui::{
      Action,
      Choice,
      MessageAction,
      add_message_action,
      choose,
      copy,
      toast,
   },
};

#[derive(Clone, Copy, Default, PartialEq, Eq, velacord_sdk::Choice)]
enum Format {
   #[default]
   #[choice(value = "code", label = "Emoji code, like <:wave:123>")]
   Code,
   #[choice(value = "link", label = "Picture link")]
   Link,
   #[choice(value = "name", label = "Just the name, like :wave:")]
   Name,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "format",
      title = "What to copy",
      description = "The emoji code works in any message, the picture link opens anywhere",
      default = Format::Code
   )]
   format: Format,
}

#[derive(Clone, PartialEq, Eq)]
struct Emoji {
   animated: bool,
   name:     String,
   id:       u64,
}

impl Emoji {
   fn text(&self, format: Format) -> String {
      match format {
         Format::Code => {
            let prefix = if self.animated { "a" } else { "" };
            format!("<{prefix}:{}:{}>", self.name, self.id)
         },
         Format::Link => {
            let kind = if self.animated { "gif" } else { "png" };
            format!("https://cdn.discordapp.com/emojis/{}.{kind}?size=128", self.id)
         },
         Format::Name => format!(":{}:", self.name),
      }
   }
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
}

fn parse_one(inside: &str) -> Option<Emoji> {
   let (animated, rest) = match inside.strip_prefix("a:") {
      Some(rest) => (true, rest),
      None => (false, inside.strip_prefix(':')?),
   };
   let (name, id) = rest.split_once(':')?;
   let valid_name = !name.is_empty()
      && name.len() <= 32
      && name.chars().all(|letter| letter.is_ascii_alphanumeric() || letter == '_');
   if !valid_name {
      return None;
   }
   Some(Emoji {
      animated,
      name: name.to_owned(),
      id: id.parse().ok()?,
   })
}

fn emojis_in(content: &str) -> Vec<Emoji> {
   let mut found: Vec<Emoji> = Vec::new();
   let mut rest = content;
   while let Some(open) = rest.find('<') {
      let after = &rest[open + 1..];
      let Some(close) = after.find('>') else {
         break;
      };
      if let Some(emoji) = parse_one(&after[..close])
         && !found.iter().any(|seen| seen.id == emoji.id)
      {
         found.push(emoji);
      }
      rest = &after[close + 1..];
   }
   found
}

fn emojis_of(message: &Message) -> Vec<Emoji> {
   emojis_in(&message.content().unwrap_or_default())
}

async fn pick(emojis: &[Emoji]) -> Option<Vec<Emoji>> {
   let mut rows = vec![Choice {
      label:  "All of them".to_owned(),
      icon:   None,
      danger: false,
   }];
   rows.extend(emojis.iter().map(|emoji| {
      Choice {
         label:  format!(":{}:", emoji.name),
         icon:   Some(Icon::Url(Emoji {
            animated: emoji.animated,
            name:     emoji.name.clone(),
            id:       emoji.id,
         }
         .text(Format::Link))),
         danger: false,
      }
   }));
   let picked = choose(
      Some("Copy which emoji?".to_owned()),
      Some("Pick one, or copy every emoji in the message".to_owned()),
      rows,
   )
   .await?;
   match usize::try_from(picked).ok()? {
      0 => Some(emojis.to_vec()),
      index => emojis.get(index - 1).map(|emoji| vec![emoji.clone()]),
   }
}

struct CopyEmojiMarkdown;

#[velacord_sdk::plugin(
   grants: [],
   settings: Options,
   description: "Copies the custom emojis in a message as emoji codes you can paste anywhere",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for CopyEmojiMarkdown {
   async fn init() -> Result<(), String> {
      let action = add_message_action(0, &MessageAction {
         row:         Choice {
            label:  "Copy emoji code".to_owned(),
            icon:   Some(Icon::Mana("EmojiGrinningFaceWithBigEyes".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    vec![],
      })
      .map_err(|err| err.name())?;
      ACTION.set(Some(action));
      Ok(())
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      !emojis_of(message).is_empty()
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      let emojis = emojis_of(message);
      let chosen = match emojis.len() {
         0 => {
            toast("This message has no custom emojis");
            return;
         },
         1 => emojis,
         _ => {
            let Some(chosen) = pick(&emojis).await else {
               toast("Nothing copied");
               return;
            };
            chosen
         },
      };
      let format = Options::load().format;
      let text = chosen
         .iter()
         .map(|emoji| emoji.text(format))
         .collect::<Vec<_>>()
         .join(if format == Format::Link { "\n" } else { " " });
      copy(&text);
      match chosen.as_slice() {
         [single] => toast(&format!("Copied :{}:", single.name)),
         many => toast(&format!("Copied {} emojis", many.len())),
      }
   }
}
