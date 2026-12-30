#![allow(
   clippy::cast_possible_truncation,
   clippy::cast_possible_wrap,
   clippy::cast_precision_loss,
   clippy::cast_sign_loss,
   clippy::suboptimal_flops,
   reason = "pixel math on a small window"
)]

mod paint;
mod scene;
mod surface;
mod window;

use std::{
   path::{
      Path,
      PathBuf,
   },
   process::Command,
   sync::{
      Arc,
      atomic::{
         AtomicBool,
         Ordering,
      },
      mpsc::{
         self,
         Receiver,
      },
   },
   thread,
   time::Duration,
};

use scene::{
   Choice,
   Page,
};

use crate::{
   discord,
   home::Home,
   install::{
      Install,
      Stage,
   },
   process,
   settings::{
      Channel,
      Settings,
   },
   trouble::{
      Explain as _,
      Result,
      Trouble,
   },
};

const CLOSING: Duration = Duration::from_secs(5);

pub enum News {
   Loading { got: u64, whole: Option<u64> },
   Placing,
   Installed { discord_runs: bool },
   Failed { loading: bool, trouble: Trouble },
   DiscordClosed,
}

pub struct Job {
   local:   PathBuf,
   channel: Option<Channel>,
   apps:    Vec<PathBuf>,
   stop:    Arc<AtomicBool>,
}

pub fn run(
   local: &Path,
   home: &Home,
   asked: Option<&Path>,
   channel: Option<Channel>,
) -> Option<Result<()>> {
   let apps = asked.map_or_else(
      || discord::installs(local),
      |folder| vec![discord::discord_inside(folder).unwrap_or_else(|| folder.to_owned())],
   );
   let before = home.picked_discord();
   let picked = apps
      .iter()
      .position(|app| Some(app) == before.as_ref())
      .unwrap_or(0);
   let job = Job {
      local: local.to_owned(),
      channel,
      apps,
      stop: Arc::default(),
   };
   let open = window::show(job, picked)?;
   Some(if open { start(home) } else { Ok(()) })
}

fn start(home: &Home) -> Result<()> {
   Command::new(home.launcher())
      .spawn()
      .explain(|| "Velacord is installed, but it couldn't open Discord.".to_owned())?;
   Ok(())
}

impl Job {
   pub fn choices(&self) -> Vec<Choice> {
      self
         .apps
         .iter()
         .map(|app| {
            let folder = discord::install_folder(app);
            Choice {
               name:   discord::kind(app).to_owned(),
               folder: folder
                  .strip_prefix(&self.local)
                  .unwrap_or(folder)
                  .display()
                  .to_string(),
            }
         })
         .collect()
   }

   pub fn opening_page(&self) -> Page {
      if self.apps.iter().any(|app| discord::phoenix(app).is_some()) {
         return Page::Ready;
      }
      Page::Stopped {
         title: "Discord Phoenix is missing",
         text:  "Install Discord Phoenix first, then open this window again.".to_owned(),
         again: false,
      }
   }

   pub fn install(&self, picked: usize) -> Receiver<News> {
      let (tell, news) = mpsc::channel();
      let (local, app, channel) = (self.local.clone(), self.apps[picked].clone(), self.channel);
      let stop = Arc::clone(&self.stop);
      thread::spawn(move || {
         let mut loading = true;
         let mut seen = |stage| {
            if stop.load(Ordering::Relaxed) {
               return Err("The window was closed.".into());
            }
            let _ = match stage {
               Stage::Loading { got, whole } => tell.send(News::Loading { got, whole }),
               Stage::Checking => Ok(()),
               Stage::Placing => {
                  loading = false;
                  tell.send(News::Placing)
               },
            };
            Ok(())
         };
         let home = Home::of(&local);
         let done = home
            .pick_discord(&app)
            .map_err(Trouble::from)
            .and_then(|()| {
               Install {
                  home: &home,
                  app: &app,
                  settings: Settings::read(&local, &app),
                  channel,
                  updated_itself: true,
               }
               .never_ran(&mut seen)
            });
         let _ = tell.send(match done {
            Ok(()) => {
               News::Installed {
                  discord_runs: discord::phoenix(&app)
                     .is_some_and(|client| !process::running(&client).is_empty()),
               }
            },
            Err(trouble) => News::Failed { loading, trouble },
         });
      });
      news
   }

   pub fn close_discord(&self, picked: usize) -> Receiver<News> {
      let (tell, news) = mpsc::channel();
      let app = self.apps[picked].clone();
      thread::spawn(move || {
         if let Some(client) = discord::phoenix(&app) {
            let open = process::running(&client);
            open.iter().for_each(process::Process::end);
            for discord in &open {
               discord.wait(CLOSING);
            }
         }
         let _ = tell.send(News::DiscordClosed);
      });
      news
   }

   pub fn stop(&self) {
      self.stop.store(true, Ordering::Relaxed);
   }
}

pub fn stopped(loading: bool, trouble: &Trouble) -> Page {
   if loading {
      return Page::Stopped {
         title: "The download stopped",
         text:  format!(
            "Check your internet connection, then try again.\n{}",
            trouble.cause()
         ),
         again: true,
      };
   }
   Page::Stopped {
      title: "That didn't work",
      text:  trouble.to_string(),
      again: true,
   }
}
