mod clock;

use std::cell::RefCell;

use velacord_sdk::{
   Tree,
   app,
   commands::{
      self,
      Branch,
      Call,
      Command,
      Form,
      Step,
   },
   menus::Choice,
   rest::{
      self,
      Method,
   },
   screen,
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
   Branch::Step(Step {
      name:   name.to_owned(),
      about:  description.to_owned(),
      fields: Vec::new(),
   })
}

fn link(code: &str) -> String {
   format!("https://discord.gg/{code}")
}

fn describe(invite: &Tree) -> Option<String> {
   let code = invite.text("code")?;
   let uses = invite.id("uses").unwrap_or(0);
   let most = invite.id("max_uses").unwrap_or(0);
   let used = match (uses, most) {
      (uses, 0) => format!("used {uses} times"),
      (uses, most) => format!("used {uses} of {most} times"),
   };
   let ends = invite
      .text("expires_at")
      .and_then(|at| iso_ms(&at))
      .map_or_else(
         || "never expires".to_owned(),
         |at| format!("expires {}", full(at)),
      );
   Some(format!("<{}> · {used} · {ends}", link(&code)))
}

async fn create() -> commands::Answer {
   match rest::send(Method::Post, PATH.to_owned(), Some("{}".to_owned())).await {
      Ok(response) if (200..300).contains(&response.status) => {
         let code = response.body.tree().and_then(|invite| invite.text("code"));
         match code {
            Some(code) => {
               let url = link(&code);
               screen::copy(&url);
               screen::toast("Friend invite copied");
               commands::Answer::Reply(format!(
                  "Your friend invite: {url}\nAnyone who opens it can add you as a friend right away. It's already copied."
               ))
            },
            None => {
               screen::toast(
                  "Discord made the invite but didn't send the link back. Check /friendinvite list",
               );
               commands::Answer::Nothing
            },
         }
      },
      Ok(response) => {
         app::warn(&format!(
            "friend-invites: create answered {}",
            response.status
         ));
         screen::toast(if response.status == 429 {
            "Discord asked to slow down. Try again in a minute"
         } else {
            "Discord didn't make a friend invite this time"
         });
         commands::Answer::Nothing
      },
      Err(err) => {
         app::warn(&format!("friend-invites: create: {err:?}"));
         screen::toast("Discord could not be reached. Try again later");
         commands::Answer::Nothing
      },
   }
}

async fn list() -> commands::Answer {
   match rest::get(PATH.to_owned()).await {
      Ok(response) if response.status == 200 => {
         let invites = response
            .body
            .tree()
            .map(|list| list.items())
            .unwrap_or_default();
         let lines: Vec<String> = invites.iter().filter_map(describe).collect();
         if lines.is_empty() {
            commands::Answer::Reply(
               "You have no friend invites. Make one with /friendinvite create".to_owned(),
            )
         } else {
            commands::Answer::Reply(format!("Your friend invites:\n{}", lines.join("\n")))
         }
      },
      Ok(response) => {
         app::warn(&format!(
            "friend-invites: list answered {}",
            response.status
         ));
         screen::toast("Couldn't load your friend invites right now");
         commands::Answer::Nothing
      },
      Err(err) => {
         app::warn(&format!("friend-invites: list: {err:?}"));
         screen::toast("Discord could not be reached. Try again later");
         commands::Answer::Nothing
      },
   }
}

async fn revoke() -> commands::Answer {
   let picked = screen::ask(
      Some("Delete all friend invites?".to_owned()),
      Some(
         "Links you shared will stop working. People who already added you stay your friends."
            .to_owned(),
      ),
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
      return commands::Answer::Nothing;
   }
   match rest::send(Method::Delete, PATH.to_owned(), None).await {
      Ok(response) if (200..300).contains(&response.status) => {
         screen::toast("All friend invites deleted");
         commands::Answer::Nothing
      },
      Ok(response) => {
         app::warn(&format!(
            "friend-invites: revoke answered {}",
            response.status
         ));
         screen::toast("Discord didn't delete the invites this time");
         commands::Answer::Nothing
      },
      Err(err) => {
         app::warn(&format!("friend-invites: revoke: {err:?}"));
         screen::toast("Discord could not be reached. Try again later");
         commands::Answer::Nothing
      },
   }
}

struct FriendInvites;

#[velacord_sdk::plugin(
   description: "Adds /friendinvite to make a link people can use to add you as a friend, list your links or delete them all",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for FriendInvites {
   async fn start() -> Result<(), String> {
      let shape = Form::Branches(vec![
         leaf(
            "create",
            "Make a link people can use to add you as a friend",
         ),
         leaf("list", "Show your friend invite links"),
         leaf("revoke", "Delete all your friend invite links"),
      ]);
      let command = commands::add(
         0u32,
         "friendinvite",
         "Make, list or delete friend invite links",
         None,
         &shape,
      )
      .map_err(|err| format!("no /friendinvite: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn run(_tag: u32, invocation: Call) -> commands::Answer {
      match invocation.path.last().map(String::as_str) {
         Some("create") => create().await,
         Some("list") => list().await,
         Some("revoke") => revoke().await,
         _ => {
            screen::toast("Pick create, list or revoke");
            commands::Answer::Nothing
         },
      }
   }
}
