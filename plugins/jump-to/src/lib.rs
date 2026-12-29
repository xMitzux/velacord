use std::cell::RefCell;

use velacord_sdk::{
   Icon,
   Tree,
   Trouble,
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   menus::{
      self,
      Choice,
      Entry,
      On,
      Row,
   },
   rest,
   screen,
   travel,
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   FirstFromMenu,
   FirstCommand,
}

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
}

async fn json_of(path: String) -> Option<Tree> {
   let response = match rest::get(path).await {
      Ok(response) => response,
      Err(err) => {
         app::warn(&format!("jump-to: request failed: {err:?}"));
         return None;
      },
   };
   if !(200..300).contains(&response.status) {
      app::warn(&format!("jump-to: request returned {}", response.status));
      return None;
   }
   response.body.tree()
}

async fn guild_of(channel: u64) -> Result<Option<u64>, ()> {
   let found = json_of(format!("/channels/{channel}")).await.ok_or(())?;
   Ok(found.id("guild_id"))
}

async fn first_message(channel: u64) -> Option<u64> {
   let list = json_of(format!("/channels/{channel}/messages?after=0&limit=1")).await?;
   list
      .items()
      .first()
      .and_then(|message| message.at("id"))
      .and_then(|id| id.as_id())
}

async fn jump_to_first(channel: u64, guild: Option<Option<u64>>) {
   let guild = match guild {
      Some(guild) => guild,
      None => {
         if let Ok(guild) = guild_of(channel).await {
            guild
         } else {
            screen::toast("Couldn't open this channel");
            return;
         }
      },
   };
   let Some(first) = first_message(channel).await else {
      screen::toast("Couldn't find the first message");
      return;
   };
   match travel::to_message(guild, channel, first) {
      Ok(()) => screen::toast("Jumping to the first message"),
      Err(Trouble::TooSoon) => screen::toast("One moment, still jumping"),
      Err(err) => {
         app::warn(&format!("jump-to: open: {}", err.name()));
         screen::toast("Couldn't jump to the first message");
      },
   }
}

struct JumpTo;

#[velacord_sdk::plugin(
   tags: Hook,
   description: "Adds a channel menu row and a /first-message command that jump to the very first message",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
)]
impl Plugin for JumpTo {
   async fn start() -> Result<(), String> {
      let row = Row {
         face:       Choice {
            label:  "Jump to first message".to_owned(),
            icon:   Some(Icon::Named("ArrowLargeUp".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   Vec::new(),
      };
      match menus::add(Hook::FirstFromMenu, On::Channel, &row) {
         Ok(action) => ACTION.set(Some(action)),
         Err(err) => app::note(&format!("jump-to: no channel menu row: {}", err.name())),
      }
      match commands::add(
         Hook::FirstCommand,
         "first-message",
         "Jump to the first message of this channel",
         None,
         &Form::Words,
      ) {
         Ok(command) => COMMAND.set(Some(command)),
         Err(err) => app::note(&format!("jump-to: no command: {}", err.name())),
      }
      if ACTION.with_borrow(Option::is_none) && COMMAND.with_borrow(Option::is_none) {
         return Err("Neither the channel menu nor commands are available here".to_owned());
      }
      Ok(())
   }

   async fn row_chosen(_tag: Hook, _child: Option<u32>, _target: On, id: u64) {
      jump_to_first(id, None).await;
   }

   async fn run(_tag: Hook, Call { spot: place, .. }: Call) -> commands::Answer {
      match place.channel {
         Some(channel) => {
            jump_to_first(channel, place.guild.map(Some)).await;
         },
         None => screen::toast("Open a channel first"),
      }
      commands::Answer::Nothing
   }
}
