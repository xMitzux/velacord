use std::cell::{
   Cell as Flag,
   RefCell,
};

use velacord_sdk::{
   Icon,
   Tree,
   Trouble,
   app,
   menus::{
      self,
      Choice,
      Entry,
      On,
      Row,
   },
   rest::{
      self,
      Method,
   },
   screen,
};

const MENU: u32 = 1;
const PACE_MS: u32 = 600;
const MOST_TRIES: u32 = 4;
const TEXT_LIKE: [i64; 3] = [0, 15, 16];

const CHOICES: [(u64, &str); 5] = [
   (0, "Off"),
   (5, "5 seconds"),
   (30, "30 seconds"),
   (120, "2 minutes"),
   (600, "10 minutes"),
];

thread_local! {
   static ACTION: RefCell<Option<Entry>> = const { RefCell::new(None) };
   static RUNNING: Flag<bool> = const { Flag::new(false) };
}

struct Channel {
   id:      u64,
   current: u64,
}

enum Change {
   Done,
   Refused,
   Failed,
}

fn channels_word(count: usize) -> String {
   if count == 1 {
      "1 channel".to_owned()
   } else {
      format!("{count} channels")
   }
}

fn retry_ms(body: &str) -> u32 {
   let seconds = Tree::parse(body)
      .and_then(|body| body.at("retry_after"))
      .and_then(|value| value.as_number())
      .unwrap_or(2.0);
   let seconds = if seconds.is_finite() {
      seconds.clamp(0.5, 60.0)
   } else {
      2.0
   };
   (seconds * 1000.0).round() as u32 + 250
}

async fn text_channels(guild: u64) -> Result<Vec<Channel>, &'static str> {
   let response = rest::get(format!("/guilds/{guild}/channels"))
      .await
      .map_err(|err| {
         app::warn(&format!("slowmode-all: channels: {}", err.name()));
         match err {
            Trouble::NotReady => "Discord is still starting. Try again in a moment",
            _ => "Couldn't load this server's channels. Try again in a moment",
         }
      })?;
   if response.status != 200 {
      app::warn(&format!("slowmode-all: channels: HTTP {}", response.status));
      return Err("Couldn't load this server's channels. Try again in a moment");
   }
   let list = response
      .body
      .tree()
      .ok_or("Couldn't read this server's channels")?;
   Ok(list
      .items()
      .iter()
      .filter(|channel| {
         channel
            .whole("type")
            .is_some_and(|kind| TEXT_LIKE.contains(&kind))
      })
      .filter_map(|channel| {
         Some(Channel {
            id:      channel.id("id")?,
            current: channel.id("rate_limit_per_user").unwrap_or(0),
         })
      })
      .collect())
}

async fn change(channel: u64, seconds: u64) -> Change {
   for _ in 0..MOST_TRIES {
      let sent = rest::send(
         Method::Patch,
         format!("/channels/{channel}"),
         Some(format!("{{\"rate_limit_per_user\":{seconds}}}")),
      )
      .await;
      match sent {
         Ok(response) if (200..300).contains(&response.status) => return Change::Done,
         Ok(response) if response.status == 429 => {
            app::sleep(retry_ms(&response.body.text())).await
         },
         Ok(response) if response.status == 403 => return Change::Refused,
         Ok(response) => {
            app::warn(&format!(
               "slowmode-all: channel {channel}: HTTP {}",
               response.status
            ));
            return Change::Failed;
         },
         Err(err) => {
            app::warn(&format!("slowmode-all: channel {channel}: {}", err.name()));
            return Change::Failed;
         },
      }
   }
   Change::Failed
}

async fn confirm(label: &str, seconds: u64, count: usize) -> bool {
   let title = if seconds == 0 {
      "Turn slow mode off everywhere?".to_owned()
   } else {
      format!("Set slow mode to {} everywhere?", label.to_lowercase())
   };
   let message = format!(
      "This changes {} in this server. It takes about {} seconds.",
      channels_word(count),
      (count as u64 * u64::from(PACE_MS)).div_ceil(1000).max(1)
   );
   let picked = screen::ask(Some(title), Some(message), vec![
      Choice {
         label:  if seconds == 0 {
            "Turn off".to_owned()
         } else {
            "Set slow mode".to_owned()
         },
         icon:   None,
         danger: false,
      },
      Choice {
         label:  "Cancel".to_owned(),
         icon:   None,
         danger: false,
      },
   ])
   .await;
   picked == Some(0)
}

async fn run(guild: u64, seconds: u64, label: &str) {
   let channels = match text_channels(guild).await {
      Ok(channels) => channels,
      Err(reason) => {
         screen::toast(reason);
         return;
      },
   };
   if channels.is_empty() {
      screen::toast("This server has no text channels");
      return;
   }
   if !confirm(label, seconds, channels.len()).await {
      screen::toast("Nothing was changed");
      return;
   }
   let pending = channels
      .iter()
      .filter(|channel| channel.current != seconds)
      .collect::<Vec<_>>();
   let already = channels.len() - pending.len();
   if !pending.is_empty() {
      screen::toast(&format!(
         "Setting slow mode in {}\u{2026}",
         channels_word(pending.len())
      ));
   }
   let (mut done, mut refused, mut failed) = (0usize, 0usize, 0usize);
   for (index, channel) in pending.iter().enumerate() {
      if index > 0 {
         app::sleep(PACE_MS).await;
      }
      match change(channel.id, seconds).await {
         Change::Done => done += 1,
         Change::Refused => refused += 1,
         Change::Failed => failed += 1,
      }
   }
   let changed = done + already;
   if changed > 0 {
      if seconds == 0 {
         screen::toast(&format!("Slow mode is off in {}", channels_word(changed)));
      } else {
         screen::toast(&format!(
            "Slow mode set to {} in {}",
            label.to_lowercase(),
            channels_word(changed)
         ));
      }
   }
   if refused + failed > 0 {
      let reason = if refused > 0 && failed == 0 {
         ". You're missing the Manage Channels permission there"
      } else {
         ""
      };
      screen::toast(&format!(
         "Couldn't change {}{reason}",
         channels_word(refused + failed)
      ));
   }
}

struct SlowmodeAll;

#[velacord_sdk::plugin(
   description: "Adds a Slow mode everywhere row to the server menu that sets the same slow mode in every text channel at once",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SlowmodeAll {
   async fn start() -> Result<(), String> {
      let action = menus::add(MENU, On::Guild, &Row {
         face:       Choice {
            label:  "Slow mode everywhere".to_owned(),
            icon:   Some(Icon::Named("ChatSlowMode".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: false,
         children:   CHOICES
            .iter()
            .map(|(_, label)| {
               Choice {
                  label:  (*label).to_owned(),
                  icon:   None,
                  danger: false,
               }
            })
            .collect(),
      })
      .map_err(|err| err.name().to_owned())?;
      ACTION.set(Some(action));
      Ok(())
   }

   async fn row_chosen(_tag: u32, child: Option<u32>, _target: On, id: u64) {
      let Some(&(seconds, label)) =
         child.and_then(|child| CHOICES.get(usize::try_from(child).ok()?))
      else {
         return;
      };
      if RUNNING.replace(true) {
         screen::toast("Slow mode is already being changed. Wait until it's done");
         return;
      }
      run(id, seconds, label).await;
      RUNNING.set(false);
   }
}
