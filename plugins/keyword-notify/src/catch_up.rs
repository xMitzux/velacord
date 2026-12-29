use std::time::Duration;

use velacord_sdk::{
   Tree,
   app,
   rest,
   screen::{
      self,
      Note,
   },
   store,
};

use crate::{
   Found,
   STATE,
   announce,
   clock::first_id_at,
   record,
};

const LAST_CHECK: &str = "lastCatchUp";
const PAGE_SIZE: usize = 25;
const MOST_PAGES: usize = 40;
const MOST_TRIES: usize = 5;
const MOST_NOTICES: usize = 3;
const OVERLAP: u64 = 15 * 60 * 1000;
const GAP: Duration = Duration::from_secs(6);
const SETTLE: Duration = Duration::from_secs(15);
const LONGEST_WAIT: f64 = 900.0;

enum Trouble {
   Stopped,
   NotAllowed(u16),
   Failed(String),
}

async fn pause(time: Duration) {
   app::sleep(u32::try_from(time.as_millis()).unwrap_or(u32::MAX)).await;
}

fn interval_of(run: u64) -> Option<Duration> {
   STATE.with_borrow(|state| {
      let minutes = state.choices.as_ref()?.catch_up_after?;
      (state.run == run).then(|| Duration::from_secs(minutes * 60))
   })
}

fn last_check() -> Option<u64> {
   Tree::parse(&store::read(LAST_CHECK)?)?.as_id()
}

fn save_check(time: u64) {
   if let Err(err) = store::write(LAST_CHECK, &time.to_string()) {
      app::warn(&format!(
         "keyword-notify: the time of the check was not saved: {}",
         err.name()
      ));
   }
}

fn asked_to_wait(body: &str) -> f64 {
   Tree::parse(body)
      .and_then(|answer| answer.number("retry_after"))
      .unwrap_or_default()
      .max(0.0)
}

async fn ask(run: u64, path: &str) -> Result<Tree, Trouble> {
   for _ in 0..MOST_TRIES {
      if interval_of(run).is_none() {
         return Err(Trouble::Stopped);
      }
      let answer = rest::get(path.to_owned()).await;
      pause(GAP).await;
      let response = answer.map_err(|err| Trouble::Failed(err.name().to_owned()))?;
      match response.status {
         200 => {
            return response
               .body
               .tree()
               .ok_or_else(|| Trouble::Failed("the answer could not be read".to_owned()));
         },
         202 | 429 => {
            let seconds = asked_to_wait(&response.body.text());
            if seconds > LONGEST_WAIT {
               return Err(Trouble::Failed("Discord asked for a long break".to_owned()));
            }
            pause(Duration::from_secs_f64(seconds)).await;
         },
         status @ (403 | 404) => return Err(Trouble::NotAllowed(status)),
         status => return Err(Trouble::Failed(format!("status {status}"))),
      }
   }
   Err(Trouble::Failed("Discord kept asking to wait".to_owned()))
}

fn messages_in(page: &Tree) -> Vec<Tree> {
   page
      .at("messages")
      .map(|groups| groups.items().iter().flat_map(Tree::items).collect())
      .unwrap_or_default()
}

async fn search(run: u64, server: u64, since: u64, found: &mut Vec<Found>) -> Result<(), Trouble> {
   let first = first_id_at(since);
   for page in 0..MOST_PAGES {
      let offset = page * PAGE_SIZE;
      let path = format!(
         "/guilds/{server}/messages/search?min_id={first}&sort_by=timestamp&sort_order=asc&offset={offset}"
      );
      let messages = messages_in(&ask(run, &path).await?);
      STATE.with_borrow_mut(|state| {
         found.extend(
            messages
               .iter()
               .filter_map(|message| state.check(message, server)),
         );
      });
      if messages.len() < PAGE_SIZE {
         return Ok(());
      }
   }
   app::note("keyword-notify: a server had more new messages than one check looks at");
   Ok(())
}

async fn check_servers(run: u64, since: u64) -> Result<bool, Trouble> {
   let servers = STATE.with_borrow(|state| state.watched());
   let mut is_complete = true;
   let mut total = 0;
   for server in servers {
      let mut found = Vec::new();
      let result = search(run, server, since, &mut found).await;
      for one in found {
         let entry = record(one).await;
         total += 1;
         if total <= MOST_NOTICES {
            announce(&entry);
         }
      }
      match result {
         Ok(()) => {},
         Err(Trouble::Stopped) => return Err(Trouble::Stopped),
         Err(Trouble::NotAllowed(status)) => {
            app::note(&format!(
               "keyword-notify: a server can't be searched: status {status}"
            ));
         },
         Err(Trouble::Failed(reason)) => {
            app::warn(&format!(
               "keyword-notify: a server was not checked, the next check starts from the same time: {reason}"
            ));
            is_complete = false;
         },
      }
   }
   if total > MOST_NOTICES {
      let more = total - MOST_NOTICES;
      let word = if more == 1 { "match" } else { "matches" };
      screen::notify(&Note::new(
         &format!("{more} more keyword {word}"),
         "Open the settings of Keyword Notify to see them",
      ));
   }
   Ok(is_complete)
}

fn first_wait(interval: Duration) -> Duration {
   let Some(last) = last_check() else {
      save_check(app::clock());
      return interval;
   };
   let passed = Duration::from_millis(app::clock().saturating_sub(last));
   interval.saturating_sub(passed).max(SETTLE)
}

pub async fn keep_checking(run: u64) {
   let Some(interval) = interval_of(run) else {
      return;
   };
   pause(first_wait(interval)).await;
   while let Some(interval) = interval_of(run) {
      let started = app::clock();
      let since = last_check().unwrap_or(started).saturating_sub(OVERLAP);
      match check_servers(run, since).await {
         Ok(true) => save_check(started),
         Ok(false) => {},
         Err(_) => return,
      }
      pause(interval).await;
   }
}
