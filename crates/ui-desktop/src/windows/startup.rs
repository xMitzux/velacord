use std::{
   env,
   ffi::OsString,
   path::{
      Path,
      PathBuf,
   },
};

use windows_sys::Win32::Graphics::Gdi::AddFontResourceW;

use super::{
   registry::{
      self,
      Key,
   },
   wide,
   windows_error,
};
use crate::{
   Autostart,
   Error,
};

const EXE: &str = "velacord.exe";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const OURS: &str = "Velacord";
const LINKS: &str = r"Software\Classes\discord";
const LINK_COMMAND: &str = r"Software\Classes\discord\shell\open\command";
const FONTS: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Fonts";
const MINIMIZED: &str = " -- --start-minimized";

pub fn launcher() -> Option<PathBuf> {
   let named = env::var_os("VELACORD_RESTART_EXE")
      .map(PathBuf::from)
      .filter(|path| {
         path
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case(EXE))
            && path.is_file()
      });
   named.or_else(|| {
      let installed = Path::new(&env::var_os("LOCALAPPDATA")?)
         .join("Velacord")
         .join(EXE);
      installed.is_file().then_some(installed)
   })
}

fn installed() -> Result<PathBuf, Error> {
   launcher().ok_or_else(|| Error::new("there's no Velacord launcher here"))
}

fn command(launcher: &Path, args: &str) -> OsString {
   let mut command = OsString::from("\"");
   command.push(launcher);
   command.push("\"");
   command.push(args);
   command
}

pub fn open_with_system(mode: Autostart) -> Result<(), Error> {
   let args = match mode {
      Autostart::Disabled => return registry::remove(RUN, OURS),
      Autostart::Normal => "",
      Autostart::Minimized => MINIMIZED,
   };
   registry::write(RUN, OURS, command(&installed()?, args))
}

pub fn own_links() -> Result<(), Error> {
   let ours = format!("\"{}\" -- --url -- \"%1\"", installed()?.display());
   let discord = this_program()?;
   watch("discord links", LINKS, move || {
      match registry::read(LINK_COMMAND, "") {
         Some(now) if now == ours || after(&now, &discord).is_none() => Ok(()),
         _ => registry::write(LINK_COMMAND, "", &ours),
      }
   })
}

pub fn own_startup() -> Result<(), Error> {
   let launcher = installed()?;
   let own = launcher.display().to_string();
   let discord = this_program()?;
   let updater = updater_of(Path::new(&discord));
   watch("discord startup", RUN, move || {
      let entries = registry::texts(RUN)?;
      let have_ours = entries.iter().any(|(name, _)| name == OURS);
      for (name, started) in entries.iter().filter(|(name, _)| name != OURS) {
         let args = discord_args(started, &discord, updater.as_deref());
         if have_ours {
            if args.is_some() || after(started, &own).is_some() {
               registry::remove(RUN, name)?;
            }
         } else if let Some(args) = args {
            registry::write(RUN, name, command(&launcher, &args))?;
         }
      }
      Ok(())
   })
}

fn watch(
   what: &'static str,
   path: &str,
   look: impl FnMut() -> Result<(), Error> + Send + 'static,
) -> Result<(), Error> {
   let key = Key::watched(path)?;
   crate::spawn(&format!("velacord-{}", what.replace(' ', "-")), move || {
      if let Err(err) = key.check_on_change(look) {
         log::warn!("{what}: {err}");
      }
   })
}

fn this_program() -> Result<String, Error> {
   env::current_exe()
      .map(|exe| exe.display().to_string())
      .map_err(|err| Error::new(format!("trouble with the path of this program: {err}")))
}

fn updater_of(discord: &Path) -> Option<String> {
   let build = discord.parent()?;
   if !build
      .file_name()?
      .to_str()?
      .to_ascii_lowercase()
      .starts_with("phoenix-")
   {
      return None;
   }
   let updater = build.parent()?.join("Update.exe");
   updater.is_file().then(|| updater.display().to_string())
}

fn after<'a>(text: &'a str, wanted: &str) -> Option<&'a str> {
   text
      .char_indices()
      .map(|(at, _)| &text[at..])
      .find_map(|rest| {
         let mut letters = rest.chars();
         wanted
            .chars()
            .all(|want| {
               letters
                  .next()
                  .is_some_and(|have| have.to_lowercase().eq(want.to_lowercase()))
            })
            .then(|| letters.as_str())
      })
}

fn discord_args(started: &str, discord: &str, updater: Option<&str>) -> Option<String> {
   if let Some(args) = after(started, discord) {
      return Some(args.trim_start_matches('"').to_owned());
   }
   after(started, updater?)?;
   after(started, "--processStart")?;
   let args = after(started, "--start-minimized").map_or("", |_| MINIMIZED);
   Some(args.to_owned())
}

pub fn add_user_font(name: &str, path: &Path) -> Result<(), Error> {
   registry::write(FONTS, &format!("{name} (TrueType)"), path)?;
   let file = wide(path);
   if unsafe { AddFontResourceW(file.as_ptr()) } == 0 {
      return Err(windows_error("AddFontResourceW"));
   }
   Ok(())
}

#[cfg(test)]
mod tests {
   use super::{
      after,
      discord_args,
   };

   const DISCORD: &str = r"C:\A\Discord\phoenix-2.0.1\Discord.exe";
   const UPDATER: Option<&str> = Some(r"C:\A\Discord\Update.exe");

   #[test]
   fn discord_in_the_startup_list_is_recognised() {
      for (started, args) in [
         (
            r#""c:\a\discord\phoenix-2.0.1\discord.exe" --start-minimized"#,
            Some(" --start-minimized"),
         ),
         (r"C:\A\Discord\phoenix-2.0.1\Discord.exe", Some("")),
         (
            r#""C:\A\Discord\Update.exe" --processStart Discord.exe"#,
            Some(""),
         ),
         (
            r#""C:\A\Discord\Update.exe" --processStart Discord.exe --process-start-args --start-minimized"#,
            Some(" -- --start-minimized"),
         ),
         (r#""C:\A\Discord\Update.exe" --squirrel-firstrun"#, None),
         (
            r#""C:\A\DiscordPTB\Update.exe" --processStart DiscordPTB.exe"#,
            None,
         ),
         (
            r#""C:\A\FACEIT\update.exe" --processStart "FACEIT.exe""#,
            None,
         ),
      ] {
         assert_eq!(
            discord_args(started, DISCORD, UPDATER).as_deref(),
            args,
            "{started}"
         );
      }
      assert_eq!(
         discord_args(
            r#""C:\A\Discord\Update.exe" --processStart Discord.exe"#,
            DISCORD,
            None
         ),
         None
      );
   }

   #[test]
   fn letters_that_grow_in_lower_case_do_not_move_the_rest() {
      let home = r#""C:\Users\İrem\Discord.exe" --start-minimized"#;
      assert_eq!(
         after(home, r"c:\users\İREM\discord.exe"),
         Some("\" --start-minimized")
      );
      assert_eq!(after("abc", "abcd"), None);
      assert_eq!(after("", "a"), None);
   }
}
