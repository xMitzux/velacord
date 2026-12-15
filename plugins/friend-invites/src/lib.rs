mod clock;

use std::cell::RefCell;

use velacord::plugin::{
   commands::{
      Branch,
      Command,
      CommandShape,
      Invocation,
      Outcome,
      Subcommand,
      declare_command,
   },
   discord::get,
   discord_write::{
      Write,
      WriteMethod,
      send,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   types::Place,
   ui::{
      Choice,
      choose,
      copy,
      toast,
   },
};

use crate::clock::{
   full,
   iso_ms,
};

const PATH: &str = "/users/@me/invites";

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
}

fn leaf(name: &str, description: &str) -> Branch {
   Branch::Subcommand(Subcommand {
      name:        name.to_owned(),
      description: description.to_owned(),
      options:     Vec::new(),
   })
}

fn link(code: &str) -> String {
   format!("https://discord.gg/{code}")
}

fn describe(invite: &Value) -> Option<String> {
   let code = invite.get("code")?.text()?;
   let uses = invite.get("uses").and_then(|uses| uses.unsigned()).unwrap_or(0);
   let most = invite.get("max_uses").and_then(|most| most.unsigned()).unwrap_or(0);
   let used = match (uses, most) {
      (uses, 0) => format!("used {uses} times"),
      (uses, most) => format!("used {uses} of {most} times"),
   };
   let ends = invite
      .get("expires_at")
      .and_then(|at| at.text())
      .and_then(|at| iso_ms(&at))
      .map_or_else(|| "never expires".to_owned(), |at| format!("expires {}", full(at)));
   Some(format!("<{}> · {used} · {ends}", link(&code)))
}

async fn create() -> Outcome {
   let request = Write {
      method: WriteMethod::Post,
      path:   PATH.to_owned(),
      body:   Some("{}".to_owned()),
   };
   match send(request).await {
      Ok(response) if (200..300).contains(&response.status) => {
         let code = Value::parse(&response.body).and_then(|invite| invite.get("code")?.text());
         match code {
            Some(code) => {
               let url = link(&code);
               copy(&url);
               toast("Friend invite copied");
               Outcome::Reply(format!(
                  "Your friend invite: {url}\nAnyone who opens it can add you as a friend right away. It's already copied."
               ))
            },
            None => {
               toast("Discord made the invite but didn't send the link back. Check /friendinvite list");
               Outcome::None
            },
         }
      },
      Ok(response) => {
         write(Level::Warn, &format!("friend-invites: create answered {}", response.status));
         toast(if response.status == 429 {
            "Discord asked to slow down. Try again in a minute"
         } else {
            "Discord didn't make a friend invite this time"
         });
         Outcome::None
      },
      Err(err) => {
         write(Level::Warn, &format!("friend-invites: create: {err:?}"));
         toast("Discord could not be reached. Try again later");
         Outcome::None
      },
   }
}

async fn list() -> Outcome {
   match get(PATH.to_owned()).await {
      Ok(response) if response.status == 200 => {
         let invites = Value::parse(&response.body).map(|list| list.items()).unwrap_or_default();
         let lines: Vec<String> = invites.iter().filter_map(describe).collect();
         if lines.is_empty() {
            Outcome::Reply("You have no friend invites. Make one with /friendinvite create".to_owned())
         } else {
            Outcome::Reply(format!("Your friend invites:\n{}", lines.join("\n")))
         }
      },
      Ok(response) => {
         write(Level::Warn, &format!("friend-invites: list answered {}", response.status));
         toast("Couldn't load your friend invites right now");
         Outcome::None
      },
      Err(err) => {
         write(Level::Warn, &format!("friend-invites: list: {err:?}"));
         toast("Discord could not be reached. Try again later");
         Outcome::None
      },
   }
}

async fn revoke() -> Outcome {
   let picked = choose(
      Some("Delete all friend invites?".to_owned()),
      Some("Links you shared will stop working. People who already added you stay your friends.".to_owned()),
      vec![
         Choice {
            label:  "Delete them".to_owned(),
            icon:   None,
            danger: true,
         },
         Choice {
            label:  "Keep them".to_owned(),
            icon:   None,
            danger: false,
         },
      ],
   )
   .await;
   if picked != Some(0) {
      return Outcome::None;
   }
   let request = Write {
      method: WriteMethod::Delete,
      path:   PATH.to_owned(),
      body:   None,
   };
   match send(request).await {
      Ok(response) if (200..300).contains(&response.status) => {
         toast("All friend invites deleted");
         Outcome::None
      },
      Ok(response) => {
         write(Level::Warn, &format!("friend-invites: revoke answered {}", response.status));
         toast("Discord didn't delete the invites this time");
         Outcome::None
      },
      Err(err) => {
         write(Level::Warn, &format!("friend-invites: revoke: {err:?}"));
         toast("Discord could not be reached. Try again later");
         Outcome::None
      },
   }
}

struct FriendInvites;

#[velacord_sdk::plugin(
   grants: [discord_write],
   description: "Adds /friendinvite to make a link people can use to add you as a friend, list your links or delete them all",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for FriendInvites {
   async fn init() -> Result<(), String> {
      let shape = CommandShape::Subcommands(vec![
         leaf("create", "Make a link people can use to add you as a friend"),
         leaf("list", "Show your friend invite links"),
         leaf("revoke", "Delete all your friend invite links"),
      ]);
      let command = declare_command(0, "friendinvite", "Make, list or delete friend invite links", None, &shape)
         .map_err(|err| format!("no /friendinvite: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn invoked(_tag: u32, invocation: Invocation, _place: Place) -> Outcome {
      match invocation.path.last().map(String::as_str) {
         Some("create") => create().await,
         Some("list") => list().await,
         Some("revoke") => revoke().await,
         _ => {
            toast("Pick create, list or revoke");
            Outcome::None
         },
      }
   }
}
