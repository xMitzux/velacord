use velacord_sdk::{
   Icon,
   Message,
   emoji,
   emoji::Custom,
   menus,
   menus::{
      Choice,
      Menu,
      Row,
   },
   screen,
};

velacord_sdk::options! {
   format = one_of Format {
      *Code "Emoji code, like <:wave:123>",
      Link "Picture link",
      Name "Just the name, like :wave:",
   },
      "What to copy",
      "The emoji code works in any message, the picture link opens anywhere";
}

fn written(emoji: &Custom, format: Format) -> String {
   match format {
      Format::Code => emoji.code(),
      Format::Link => emoji.picture(128),
      Format::Name => format!(":{}:", emoji.name),
   }
}

fn emojis_in(content: &str) -> Vec<Custom> {
   let mut found: Vec<Custom> = Vec::new();
   for emoji in emoji::find(content) {
      if found.iter().all(|known| known.id != emoji.id) {
         found.push(emoji);
      }
   }
   found
}

fn emojis_of(message: &Message) -> Vec<Custom> {
   emojis_in(&message.content().unwrap_or_default())
}

async fn pick(emojis: &[Custom]) -> Option<Vec<Custom>> {
   let mut rows = vec![Choice::new("All of them")];
   rows.extend(emojis.iter().map(|emoji| {
      Choice::new(format!(":{}:", emoji.name)).drawn(Icon::Linked(emoji.picture(128)))
   }));
   let picked = screen::ask(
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
   options: Options,
   description: "Copies the custom emojis in a message as emoji codes you can paste anywhere",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for CopyEmojiMarkdown {
   async fn start() -> Result<(), String> {
      menus::keep(
         0u32,
         Menu::Message,
         Row::new("Copy emoji code", "EmojiGrinningFaceWithBigEyes").asking(),
      )?;
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      !emojis_of(message).is_empty()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let emojis = emojis_of(message);
      let chosen = match emojis.len() {
         0 => {
            screen::toast("This message has no custom emojis");
            return;
         },
         1 => emojis,
         _ => {
            let Some(chosen) = pick(&emojis).await else {
               screen::toast("Nothing copied");
               return;
            };
            chosen
         },
      };
      let format = Options::load().format;
      let text = chosen
         .iter()
         .map(|emoji| written(emoji, format))
         .collect::<Vec<_>>()
         .join(if format == Format::Link { "\n" } else { " " });
      screen::copy(&text);
      match chosen.as_slice() {
         [single] => screen::toast(&format!("Copied :{}:", single.name)),
         many => screen::toast(&format!("Copied {} emojis", many.len())),
      }
   }
}
