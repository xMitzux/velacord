use serde_json::json;

use crate::{
   PluginFacts,
   console::{
      self,
      Line,
   },
   update::VERSION,
};

pub const COMMAND: &str = "debug";
pub const DESCRIPTION: &str = "Post details about this device and what Velacord logged lately";

const FILE: &str = "velacord-debug.txt";
const EDGE: &str = "velacord-debug-report-boundary";

pub fn send(channel: &str) {
   let sent = post(channel).inspect_err(|error| log::error!("/debug: {error}"));
   crate::toast(match sent {
      Ok(()) => "Posted your debug report",
      Err(_) => "Posting the debug report didn't work",
   });
}

fn post(channel: &str) -> Result<(), String> {
   let platform = crate::platform().ok_or("no platform")?;
   let report = Report {
      about:    platform.about(),
      plugins:  crate::plugins(),
      problems: console::problems(),
      lines:    console::lines(),
   };
   let path = format!("/channels/{channel}/messages");
   let kind = format!("multipart/form-data; boundary={EDGE}");
   let headers = vec![("Content-Type".to_owned(), kind)];
   let body = form(&report.message(), &report.file()).into_bytes();
   match platform.discord("POST", &path, headers, body) {
      Ok(answer) if answer.is_success() => Ok(()),
      Ok(answer) => Err(format!("Discord's answer was {}", answer.status)),
      Err(error) => Err(error.to_string()),
   }
}

struct Report {
   about:    Vec<(&'static str, String)>,
   plugins:  Vec<PluginFacts>,
   problems: u32,
   lines:    Vec<Line>,
}

impl Report {
   fn named(&self, chosen: impl Fn(&PluginFacts) -> bool) -> Vec<&str> {
      let chosen = self.plugins.iter().filter(|plugin| chosen(plugin));
      chosen.map(|plugin| plugin.name.as_str()).collect()
   }

   fn device(&self) -> impl Iterator<Item = String> {
      let details = self
         .about
         .iter()
         .map(|(what, value)| format!("{what}: {value}"));
      std::iter::once(format!("Velacord {VERSION}")).chain(details)
   }

   fn message(&self) -> String {
      let on = self.named(|plugin| plugin.state.is_on());
      let failed = self.named(|plugin| plugin.state.error().is_some());
      let names = if on.is_empty() {
         "none".to_owned()
      } else {
         on.join(", ")
      };
      let mut lines = vec!["**Report from Velacord**".to_owned()];
      lines.extend(self.device());
      lines.push(format!(
         "Plugins that run: {} of {} ({names})",
         on.len(),
         self.plugins.len()
      ));
      lines.push(format!("Errors logged: {}", self.problems));
      if !failed.is_empty() {
         lines.push(format!("These didn't load: {}", failed.join(", ")));
      }
      lines.join("\n")
   }

   fn file(&self) -> String {
      let plugins = self.plugins.iter().map(|plugin| {
         let state = match plugin.state.error() {
            Some(error) => format!("failed: {error}"),
            None => if plugin.state.is_on() { "on" } else { "off" }.to_owned(),
         };
         let version = plugin.header.version.as_deref().unwrap_or("?");
         format!("{} {version} ({state})", plugin.name)
      });
      let oldest_first = self.lines.iter().rev();
      let logged =
         oldest_first.map(|Line { level, time, text }| format!("{time} {level:<5} {text}"));
      let heading = |name: &str| [String::new(), name.to_owned()];
      let mut lines = self.device().collect::<Vec<_>>();
      lines.extend(heading("Plugins").into_iter().chain(plugins));
      lines.extend(
         heading("What was logged, newest at the end")
            .into_iter()
            .chain(logged),
      );
      lines.push(String::new());
      lines.join("\n")
   }
}

fn form(message: &str, file: &str) -> String {
   let about = json!({ "content": message, "attachments": [{ "id": 0, "filename": FILE }] });
   let attached = format!("files[0]\"; filename=\"{FILE}");
   let mut form = String::new();
   for (name, kind, content) in [
      (
         "payload_json",
         "application/json",
         about.to_string().as_str(),
      ),
      (&attached, "text/plain", file),
   ] {
      form += &format!("--{EDGE}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n");
      form += &format!("Content-Type: {kind}\r\n\r\n{content}\r\n");
   }
   form + "--" + EDGE + "--\r\n"
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::{
      Header,
      PluginStatus,
   };

   #[test]
   fn a_report_names_the_device_the_plugins_and_the_log() {
      let plugin = |name: &str, state| {
         PluginFacts {
            permissions: Vec::new(),
            settings: Vec::new(),
            header: Header::default(),
            name: name.to_owned(),
            installed: true,
            state,
         }
      };
      let line = |text: &str| {
         Line {
            level: log::Level::Warn,
            time:  "01:02:03".to_owned(),
            text:  text.to_owned(),
         }
      };
      let mut report = Report {
         about:    vec![("System", "Windows".to_owned())],
         plugins:  vec![
            plugin("a", PluginStatus::On),
            plugin("b", PluginStatus::Off),
            plugin("c", PluginStatus::Failed("no".to_owned())),
         ],
         problems: 2,
         lines:    vec![line("new"), line("old")],
      };
      report.plugins[0].header.version = Some("1.2".to_owned());
      let message = format!(
         "**Report from Velacord**\nVelacord {VERSION}\nSystem: Windows\nPlugins that run: 2 of 3 \
          (a, c)\nErrors logged: 2\nThese didn't load: c"
      );
      assert_eq!(report.message(), message);
      let file = format!(
         "Velacord {VERSION}\nSystem: Windows\n\nPlugins\na 1.2 (on)\nb ? (off)\nc ? (failed: \
          no)\n\nWhat was logged, newest at the end\n01:02:03 WARN  old\n01:02:03 WARN  new\n"
      );
      assert_eq!(report.file(), file);
      report.plugins.clear();
      assert!(
         report
            .message()
            .ends_with("Plugins that run: 0 of 0 (none)\nErrors logged: 2")
      );
   }

   #[test]
   fn the_form_has_two_parts() {
      let form = form("a \"b\"", "log\n");
      let parts = form.split(&format!("--{EDGE}")).collect::<Vec<_>>();
      let [nothing, message, file, end] = parts[..] else {
         panic!("{form}");
      };
      assert_eq!((nothing, end), ("", "--\r\n"));
      let (head, content) = message.split_once("\r\n\r\n").unwrap();
      let expected = "\r\nContent-Disposition: form-data; name=\"payload_json\"\r\nContent-Type: \
                      application/json";
      assert_eq!(head, expected);
      let content = serde_json::from_str::<serde_json::Value>(content).unwrap();
      assert_eq!(content["content"], "a \"b\"");
      assert_eq!(
         content["attachments"],
         json!([{ "id": 0, "filename": FILE }])
      );
      let expected = "\r\nContent-Disposition: form-data; name=\"files[0]\"; \
                      filename=\"velacord-debug.txt\"\r\nContent-Type: text/plain\r\n\r\nlog\n\r\n";
      assert_eq!(file, expected);
   }
}
