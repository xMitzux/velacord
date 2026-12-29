use std::{
   collections::BTreeSet,
   thread,
   time::Duration,
};

use misstep::{
   OptionExt as _,
   Result,
   bail,
};
use phoenix_runtime::ButtonSpot;
use serde::Deserialize;
use serde_json::json;

use crate::{
   commands,
   shell::Shell,
};

const DRAWS_IN: Duration = Duration::from_secs(6);
const SETTLES_IN: Duration = Duration::from_secs(4);
const FEW: usize = 12;
const LARGEST_OWN_ID: u64 = (1 << 22) - 1;

#[derive(Default)]
pub struct Report {
   pub failures: Vec<String>,
   pub notes:    Vec<String>,
}

impl Report {
   pub fn note(&mut self, note: impl Into<String>) {
      self.notes.push(note.into());
   }

   pub fn fail(&mut self, failure: impl Into<String>) {
      self.failures.push(failure.into());
   }

   pub fn join(&mut self, other: Self) {
      self.failures.extend(other.failures);
      self.notes.extend(other.notes);
   }
}

pub fn health(shell: Shell<'_>) -> Result<Report> {
   #[derive(Deserialize)]
   struct Health {
      patches: Vec<Patch>,
   }
   #[derive(Deserialize)]
   struct Patch {
      name:  String,
      error: Option<String>,
   }

   let mut report = Report::default();
   let Health { patches } = shell.get("/health")?;
   report.note(format!("{} hooks recorded", patches.len()));
   for Patch { name, error } in patches {
      if let Some(error) = error {
         report.fail(format!("hook {name} did not land: {error}"));
      }
   }
   for plugin in shell.plugins()?.into_iter().filter(|plugin| plugin.enabled) {
      if let Some(error) = plugin.error {
         report.fail(format!("plugin {} did not start: {error}", plugin.name));
      }
   }
   commands_fit(shell, &mut report)?;
   Ok(report)
}

fn commands_fit(shell: Shell<'_>, report: &mut Report) -> Result<()> {
   let guilds = shell.command(&json!({ "type": "list_guilds" }))?;
   let first = commands::guild_ids(&guilds).and_then(|ids| ids.into_iter().next());
   if first.is_none() {
      report.fail("the account is in no server, so the client is signed out");
   }
   for command in commands::CHECKED {
      let answer = match (command, &first) {
         ("list_guilds", _) => guilds.clone(),
         ("guild_mute_settings", None) => continue,
         ("guild_mute_settings", Some(guild)) => {
            shell.command(&json!({ "type": command, "guild_id": guild }))?
         },
         ("list_relationships", _) => {
            shell.command(&json!({ "type": command, "filter": "online" }))?
         },
         _ => shell.command(&json!({ "type": command }))?,
      };
      match commands::check(command, &answer) {
         Ok(more) if more.len() > FEW => {
            report.note(format!("{command} also sends {} other fields", more.len()));
         },
         Ok(more) => {
            for field in more {
               report.note(format!("{command} also sends {field}"));
            }
         },
         Err(wrong) => report.fail(format!("{command} no longer fits: {wrong}")),
      }
   }
   Ok(())
}

pub fn canary(shell: Shell<'_>, wasm: &[u8]) -> Result<Report> {
   shell.ask("PUT", "/plugins/canary", wasm)?;
   shell.ask("POST", "/plugins/canary/enable", &[])?;
   thread::sleep(DRAWS_IN);
   let log = shell.ask("GET", "/logs", &[]);
   shell.ask("DELETE", "/plugins/canary", &[])?;
   Ok(canary_said(&log?))
}

fn canary_said(log: &str) -> Report {
   let mut report = Report::default();
   let said = log.lines().filter_map(|line| line.split_once("canary: "));
   let said = said.map(|(_, said)| said).collect::<BTreeSet<&str>>();
   for line in &said {
      match line.strip_prefix("refused ") {
         Some(place) if place.ends_with("not-on-this-platform") => {
            report.note(format!("this platform has no {place}"));
         },
         Some(_) => report.fail(*line),
         None => report.note(*line),
      }
   }
   let did = |what: &str| said.iter().any(|line| line.starts_with(what));
   if !did("got ") {
      report.fail("the canary logged nothing, so it did not start");
   } else if !did("drew ") {
      report
         .fail("Discord drew none of the canary's decorations: open a channel with messages first");
   }
   report
}

pub fn buttons(shell: Shell<'_>) -> Result<Report> {
   let guilds = shell.command(&json!({ "type": "list_guilds" }))?;
   let guilds = commands::guild_ids(&guilds).context("/commands: that is no list of servers")?;
   let own = |id: &String| id.parse::<u64>().is_ok_and(|id| id <= LARGEST_OWN_ID);
   if let Some(server) = guilds.iter().find(|id| !own(id)) {
      bail!(
         "buttons are pressed only on the harness's account, and this one is in server {server}"
      );
   }

   let mut report = Report::default();
   let mut pressed = 0;
   for plugin in shell.plugins()?.into_iter().filter(|plugin| plugin.enabled) {
      let path = format!("/plugins/{}/buttons", plugin.name);
      for slot in shell.get::<Vec<ButtonSpot>>(&path)? {
         pressed += 1;
         if let Err(err) = shell.post(&path, &json!({ "slot": slot })) {
            report.fail(format!("{} did not take a press: {err}", plugin.name));
         }
      }
   }
   report.note(format!("{pressed} buttons pressed"));
   thread::sleep(SETTLES_IN);
   report.failures.extend(health(shell)?.failures);
   Ok(report)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_canary_must_start_and_draw() {
      let report = canary_said("x canary: got a\nx canary: got a\nx canary: drew b\nother");
      assert_eq!(
         (report.notes, report.failures.len()),
         (vec!["drew b".to_owned(), "got a".to_owned()], 0)
      );

      let report = canary_said(
         "canary: got a\ncanary: refused tab not-on-this-platform\ncanary: refused page",
      );
      assert_eq!(report.notes, [
         "got a",
         "this platform has no tab not-on-this-platform"
      ]);
      assert_eq!(report.failures.len(), 2);
      assert_eq!(canary_said("").failures.len(), 1);
   }
}
