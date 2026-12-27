use std::{
   collections::BTreeMap,
   path::Path,
   sync::{
      Mutex,
      PoisonError,
   },
};

use serde::Serialize;

const PLUGIN: &str = "global-badges";
const TOKENS: &str = "velacordtoken";
const SENT: &str = "badge-exit.sent";
const BYE: &str = "https://velacord.dev/api/bye";
const GONE: i32 = 200;
const REFUSED: i32 = 403;

static RUNNING: Mutex<()> = Mutex::new(());

#[derive(Serialize)]
struct Bye<'a> {
   id:    &'a str,
   token: &'a str,
}

pub fn check() {
   let _ = std::thread::Builder::new()
      .name("velacord-badge-exit".to_owned())
      .spawn(run);
}

fn run() {
   let _one = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
   std::thread::sleep(std::time::Duration::from_secs(2));
   let Some(state) = crate::state() else {
      return;
   };
   if wanted() {
      return;
   }
   let Some(tokens) = tokens(&state.storage_path(PLUGIN)) else {
      return;
   };
   let sent = state.home.join(SENT);
   if std::fs::read_to_string(&sent).is_ok_and(|done| done == tokens) {
      return;
   }
   if pairs(&tokens).all(|(id, token)| leave(id, token))
      && let Err(err) = std::fs::write(&sent, &tokens)
   {
      log::warn!("badge exit: {}: {err}", sent.display());
   }
}

fn wanted() -> bool {
   crate::plugin(PLUGIN).is_some_and(|plugin| plugin.state.is_on())
}

fn tokens(storage: &Path) -> Option<String> {
   let bytes = std::fs::read(storage).ok()?;
   let mut values = serde_json::from_slice::<BTreeMap<String, serde_json::Value>>(&bytes).ok()?;
   match values.remove(TOKENS)? {
      serde_json::Value::String(text) if !text.is_empty() => Some(text),
      _ => None,
   }
}

fn pairs(text: &str) -> impl Iterator<Item = (&str, &str)> {
   text.split(',').filter_map(|pair| pair.split_once(':'))
}

fn leave(id: &str, token: &str) -> bool {
   let Ok(body) = serde_json::to_vec(&Bye { id, token }) else {
      return false;
   };
   let sent = crate::fetch::send_within(
      crate::fetch::Request {
         url:              BYE.to_owned(),
         method:           "POST".to_owned(),
         headers:          vec![("content-type".to_owned(), "application/json".to_owned())],
         body:             Some(body),
         follow_redirects: false,
      },
      |url| url == BYE,
   );
   match sent {
      Ok(response) if response.status == GONE => {
         log::info!("badge exit: velacord.dev deleted this Discord ID");
         true
      },
      Ok(response) => {
         log::warn!("badge exit: velacord.dev answered {}", response.status);
         response.status == REFUSED
      },
      Err(err) => {
         log::warn!("badge exit: {err}");
         false
      },
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn reads_tokens_from_the_plugin_storage() {
      let file =
         std::env::temp_dir().join(format!("velacord-badge-exit-{}.json", std::process::id()));
      std::fs::write(
         &file,
         r#"{"velacordtoken":"1:aa,2:bb","velacordhello":"1:5"}"#,
      )
      .unwrap();
      let text = tokens(&file).unwrap();
      assert_eq!(pairs(&text).collect::<Vec<_>>(), [("1", "aa"), ("2", "bb")]);
      std::fs::write(&file, r#"{"velacordtoken":""}"#).unwrap();
      assert_eq!(tokens(&file), None);
      std::fs::remove_file(&file).unwrap();
      assert_eq!(tokens(&file), None);
   }
}
