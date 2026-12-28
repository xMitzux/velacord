use std::sync::{
   Once,
   atomic::{
      AtomicU64,
      Ordering,
   },
};

use phoenix_runtime::{
   account,
   discord::{
      Account,
      DiscordError,
      session_request,
      token_of,
   },
   store,
};

use super::headers::Headers;
use crate::{
   client_commands::{
      self,
      Front,
   },
   front_account,
};

type Prepared = Result<(String, Headers), DiscordError>;

pub fn prepare(path: &str, headers: Headers) -> Prepared {
   static TOLD: Once = Once::new();

   if let Some(user) = front_account::user() {
      return for_user_on_screen(user, path, headers);
   }
   front_account::note_fallback();
   let why = match front() {
      Front::User(user) => {
         let own = client_commands::credentials_of(&user);
         return session_request(
            Account::Holding(&|held| is_one_of(&own, held)),
            path,
            headers,
         );
      },
      Front::NotReady => return Err(DiscordError::NoSession),
      Front::Unknown(why) => why,
   };
   if let Some(user) = account::current_user() {
      TOLD.call_once(|| {
         log::info!(
            "discord desktop: {why}, so plugin requests use the session of the open account"
         );
      });
      return session_request(
         Account::Holding(&|held| token_of(held, user)),
         path,
         headers,
      );
   }
   TOLD.call_once(|| {
      log::warn!("discord desktop: {why}, so plugin requests use the latest session");
   });
   session_request(Account::Latest, path, headers)
}

fn is_one_of(own: &[Vec<u8>], held: &str) -> bool {
   own.iter().any(|own| own == held.as_bytes())
}

fn for_user_on_screen(user: u64, path: &str, headers: Headers) -> Prepared {
   static LAST: AtomicU64 = AtomicU64::new(0);
   if LAST.swap(user, Ordering::AcqRel) != user {
      log::info!(
         "discord desktop: plugin requests use the session of account {user}, the one on screen"
      );
   }
   let mut own = client_commands::credentials_of(&user.to_string());
   if let Some(client) = front_account::client() {
      own.extend(client_commands::credentials_in(client, user));
   }
   let belongs = |held: &str| token_of(held, user) || is_one_of(&own, held);
   session_request(Account::Holding(&belongs), path, headers)
}

fn front() -> Front {
   let files = phoenix_runtime::state().map(phoenix_runtime::State::files_dir);
   match files.and_then(|files| store::main_account(&files)) {
      None => client_commands::front(),
      Some(user) if client_commands::clients_kept() => Front::User(user),
      Some(_) => Front::Unknown("neither Client::new nor the chat bar's client is hooked"),
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_whole_credentials_belong() {
      let own = [b"one".to_vec(), b"two".to_vec()];
      assert!(is_one_of(&own, "two"));
      assert!(!is_one_of(&own, "tw"));
      assert!(!is_one_of(&own, "two "));
      assert!(!is_one_of(&[], ""));
   }

   #[test]
   fn a_path_starts_with_a_slash() {
      let refused = prepare("users/@me", Headers::new());
      assert!(matches!(refused, Err(DiscordError::Path { .. })));
   }
}
