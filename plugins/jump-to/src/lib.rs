use std::cell::RefCell;

use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   discord::get,
   json::Value,
   log::{
      Level,
      write,
   },
   navigation::{
      NavigationError,
      open_message,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      Choice,
      MenuAction,
      MenuTarget,
      add_menu_action,
      toast,
   },
};

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   FirstFromMenu,
   FirstCommand,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
}

async fn json_of(path: String) -> Option<Value> {
   let response = match get(path).await {
      Ok(response) => response,
      Err(err) => {
         write(Level::Warn, &format!("jump-to: request failed: {err:?}"));
         return None;
      },
   };
   if !(200..300).contains(&response.status) {
      write(Level::Warn, &format!("jump-to: request returned {}", response.status));
      return None;
   }
   Value::parse(&response.body)
}

async fn guild_of(channel: u64) -> Result<Option<u64>, ()> {
   let found = json_of(format!("/channels/{channel}")).await.ok_or(())?;
   Ok(found.get("guild_id").and_then(|id| id.unsigned()))
}

async fn first_message(channel: u64) -> Option<u64> {
   let list = json_of(format!("/channels/{channel}/messages?after=0&limit=1")).await?;
   list
      .items()
      .first()
      .and_then(|message| message.get("id"))
      .and_then(|id| id.unsigned())
}

async fn jump_to_first(channel: u64, guild: Option<Option<u64>>) {
   let guild = match guild {
      Some(guild) => guild,
      None => {
         if let Ok(guild) = guild_of(channel).await {
            guild
         } else {
            toast("Couldn't open this channel");
            return;
         }
      },
   };
   let Some(first) = first_message(channel).await else {
      toast("Couldn't find the first message");
      return;
   };
   match open_message(guild, channel, first) {
      Ok(()) => toast("Jumping to the first message"),
      Err(NavigationError::TooFast) => toast("One moment, still jumping"),
      Err(err) => {
         write(Level::Warn, &format!("jump-to: open: {}", err.name()));
         toast("Couldn't jump to the first message");
      },
   }
}

struct JumpTo;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [discord_read, navigation],
   description: "Adds a channel menu row and a /first-message command that jump to the very first message",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
)]
impl Plugin for JumpTo {
   async fn init() -> Result<(), String> {
      let row = MenuAction {
         row:         Choice {
            label:  "Jump to first message".to_owned(),
            icon:   Some(Icon::Mana("ArrowLargeUp".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: false,
         children:    Vec::new(),
      };
      match add_menu_action(Hook::FirstFromMenu.into(), MenuTarget::Channel, &row) {
         Ok(action) => ACTION.set(Some(action)),
         Err(err) => write(Level::Info, &format!("jump-to: no channel menu row: {}", err.name())),
      }
      match register(
         Hook::FirstCommand.into(),
         "first-message",
         "Jump to the first message of this channel",
         None,
      ) {
         Ok(command) => COMMAND.set(Some(command)),
         Err(err) => write(Level::Info, &format!("jump-to: no command: {}", err.name())),
      }
      if ACTION.with_borrow(Option::is_none) && COMMAND.with_borrow(Option::is_none) {
         return Err("Neither the channel menu nor commands are available here".to_owned());
      }
      Ok(())
   }

   async fn menu_action(_tag: Hook, _child: Option<u32>, _target: MenuTarget, id: u64) {
      jump_to_first(id, None).await;
   }

   async fn command(_tag: Hook, _args: String, place: Place) -> Outcome {
      match place.channel {
         Some(channel) => {
            jump_to_first(channel, place.guild.map(Some)).await;
         },
         None => toast("Open a channel first"),
      }
      Outcome::None
   }
}
