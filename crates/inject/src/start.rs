use std::{
   env,
   ffi::{
      OsStr,
      OsString,
   },
   path::{
      Path,
      PathBuf,
   },
   process::Command,
   time::{
      Duration,
      SystemTime,
      UNIX_EPOCH,
   },
};

use crate::{
   args::{
      Asked,
      Order,
      Task,
   },
   dialogs::{
      self,
      Answer,
   },
   discord,
   home::Home,
   install::{
      Install,
      Ready,
      UPDATED_ITSELF,
   },
   process::{
      self,
      Process,
   },
   settings::Settings,
   setup,
   staged,
   trouble::{
      Explain as _,
      Result,
      note,
   },
   uninstall,
};

const DISCORD: &str = "VELACORD_DISCORD";

pub fn run() -> Result<()> {
   let opened = SystemTime::now()
      .duration_since(UNIX_EPOCH)
      .map_or(0, |time| time.as_millis());
   let local = set("LOCALAPPDATA")
      .map(PathBuf::from)
      .ok_or("Windows didn't say where your AppData folder is (LOCALAPPDATA is unset).")?;
   let home = Home::of(&local);
   let updated_itself = env::var_os(UPDATED_ITSELF).is_some();
   let channel = set("VELACORD_CHANNEL").and_then(|name| name.into_string().ok());
   for name in [UPDATED_ITSELF, "VELACORD_CHANNEL"] {
      unsafe { env::remove_var(name) };
   }

   let asked = Asked::read(env::args_os().skip(1), channel.as_deref())?;
   if let Some(pid) = asked.wait_for {
      process::wait_for(pid, Duration::from_secs(15));
   }
   let order = match asked.task {
      Task::Start(order) => order,
      Task::Uninstall { settings } => {
         return uninstall::run(&local, &home, asked.discord.as_deref(), settings.as_deref());
      },
   };

   let installing = order.loader.is_none() && !process::is_this_program(&home.launcher())?;
   if installing
      && !updated_itself
      && order == Order::default()
      && let Some(ended) = setup::run(&local, &home, asked.discord.as_deref(), asked.channel)
   {
      return ended;
   }
   let Some(app) = pick(&local, &home, asked.discord, installing) else {
      return Ok(());
   };
   let client = client_in(&app)?;
   let (loader, launcher) = if let Some(loader) = &order.loader {
      (loader.clone(), env::current_exe()?)
   } else {
      let install = Install {
         home: &home,
         app: &app,
         settings: Settings::read(&local, &app),
         channel: asked.channel,
         updated_itself,
      };
      match install.run()? {
         Ready::Loader(loader) => (loader, home.launcher()),
         Ready::NewLauncherStarted => return Ok(()),
      }
   };
   let loader = loader.canonicalize().explain(|| {
      "Velacord couldn't find its phoenix.dll. Open Velacord again to download it.".to_owned()
   })?;
   if !is_free(&client, &app, &loader, &order)? {
      return Ok(());
   }

   let app = staged::apply(&home.waiting_discord(), &app).unwrap_or_else(|trouble| {
      dialogs::alert(&trouble.for_people());
      app
   });
   let client = discord::client(&app).unwrap_or(client);
   let own_loader = order.loader.is_some().then_some(loader.as_path());
   tell("VELACORD_LAUNCHED_AT", opened.to_string());
   tell("VELACORD_RESTART_EXE", launcher);
   tell(
      "VELACORD_RESTART_ARGS",
      process::restart_line(own_loader, order.without_plugins),
   );
   if order.without_plugins {
      tell("VELACORD_GATE_ONLY", "1");
   }
   process::start(&client, &app, &loader, &order.for_discord).explain(|| {
      "Velacord couldn't start Discord. If an antivirus blocked it, allow Velacord and open it \
       again."
         .to_owned()
   })
}

fn set(name: &str) -> Option<OsString> {
   env::var_os(name).filter(|value| !value.is_empty())
}

fn tell(name: &str, value: impl AsRef<OsStr>) {
   unsafe { env::set_var(name, value) };
}

fn pick(local: &Path, home: &Home, asked: Option<PathBuf>, installing: bool) -> Option<PathBuf> {
   let picked = home.picked_discord().filter(|_| !installing);
   let app = if let Some(folder) = asked {
      let app = discord::app_in(&folder);
      if installing && let Some(app) = &app {
         note(home.pick_discord(app).map_err(Into::into));
      }
      app.unwrap_or(folder)
   } else if let Some(folder) = set(DISCORD).map(PathBuf::from) {
      discord::app_in(&folder).unwrap_or(folder)
   } else if let Some(app) = picked {
      app
   } else {
      let mut found = discord::installs(local);
      let at = match found.len() {
         0 => return Some(discord::default_app(local)),
         1 => 0,
         _ => pick_one(&found, &discord::default_app(local))?,
      };
      let app = found.swap_remove(at);
      note(home.pick_discord(&app).map_err(Into::into));
      app
   };
   tell(DISCORD, discord::install_folder(&app));
   Some(app)
}

fn pick_one(apps: &[PathBuf], usual: &Path) -> Option<usize> {
   let choices = apps
      .iter()
      .map(|app| format!("{}\n{}", discord::title(app), app.display()))
      .collect::<Vec<_>>();
   let answer = dialogs::choose(
      "Which Discord should Velacord start?",
      "Velacord found more than one Discord Phoenix install and starts the one you pick from now \
       on. Run the Velacord installer again to switch.",
      &choices,
   );
   match answer {
      Answer::Picked(at) => Some(at),
      Answer::Closed => None,
      Answer::NotShown => {
         let at = apps.iter().position(|app| app == usual).unwrap_or(0);
         dialogs::alert(&format!(
            "Velacord found {} Discord Phoenix installs and starts the one in {}.\n\nRun the \
             Velacord installer with --discord <folder> to start another.",
            apps.len(),
            apps[at].display()
         ));
         Some(at)
      },
   }
}

fn client_in(app: &Path) -> Result<PathBuf> {
   discord::phoenix(app).ok_or_else(|| {
      let folder = app.display();
      if discord::client(app).is_some() {
         format!("{folder} holds the Electron Discord app. Velacord runs on Discord Phoenix only.")
            .into()
      } else {
         format!(
            "Discord Phoenix is not installed in {folder}. Install it first, then open Velacord \
             again."
         )
         .into()
      }
   })
}

fn is_free(client: &Path, app: &Path, loader: &Path, order: &Order) -> Result<bool> {
   let open = process::running(client);
   if open.is_empty() {
      return Ok(true);
   }
   let name = loader.file_name().unwrap_or_default();
   let with_velacord = open.iter().any(|discord| discord.has_loaded(name));
   let question = match (order.without_plugins, with_velacord) {
      (true, _) => {
         Some(
            "Discord is already running.\n\nRestart it without the Velacord plugin runtime? A \
             call you are in will end.",
         )
      },
      (false, false) => {
         Some(
            "Discord is already running without Velacord.\n\nRestart it with Velacord? A call you \
             are in will end.",
         )
      },
      (false, true) => None,
   };
   if question.is_some_and(dialogs::ask) {
      open.iter().for_each(Process::end);
      for discord in &open {
         discord.wait(Duration::from_secs(5));
      }
      return Ok(true);
   }
   let pids = open.iter().map(|discord| discord.pid).collect::<Vec<_>>();
   if with_velacord && (!order.for_discord.is_empty() || !process::bring_to_front(&pids)) {
      Command::new(client)
         .args(&order.for_discord)
         .current_dir(app)
         .spawn()?;
   }
   Ok(false)
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::scratch::Folder;

   #[test]
   fn says_why_a_folder_does_not_start() {
      let folder = Folder::new();
      let app = folder.at("app");
      let told = client_in(&app).unwrap_err().for_people();
      assert!(
         told.starts_with("Discord Phoenix is not installed in "),
         "{told}"
      );
      let client = folder.put(r"app\Discord.exe", "");
      let told = client_in(&app).unwrap_err().for_people();
      assert!(
         told.ends_with("holds the Electron Discord app. Velacord runs on Discord Phoenix only."),
         "{told}"
      );
      folder.put(r"app\discord_media.exe", "");
      assert_eq!(client_in(&app).unwrap(), client);
   }
}
