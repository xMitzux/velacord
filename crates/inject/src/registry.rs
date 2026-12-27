use std::{
   io,
   path::Path,
   ptr,
};

use windows_sys::Win32::{
   Foundation::{
      ERROR_FILE_NOT_FOUND,
      ERROR_MORE_DATA,
      ERROR_NO_MORE_ITEMS,
      ERROR_SUCCESS,
      WIN32_ERROR,
   },
   Graphics::Gdi::RemoveFontResourceW,
   System::Registry::{
      HKEY_CURRENT_USER,
      KEY_QUERY_VALUE,
      REG_SZ,
      RegCloseKey,
      RegDeleteKeyValueW,
      RegEnumValueW,
      RegOpenKeyExW,
      RegSetKeyValueW,
   },
};

use crate::process::{
   text,
   wide,
};

const START: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const LINKS: &str = r"Software\Classes\discord\shell\open\command";
const FONTS: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Fonts";
const LONGEST: usize = 1 << 14;

pub fn hand_back(launcher: &Path, client: Option<&Path>) -> io::Result<()> {
   for (name, command) in texts(START)? {
      let Some(rest) = started_by(&command, launcher) else {
         continue;
      };
      if name == "Velacord" {
         write(START, &name, None)?;
      } else if let Some(client) = client {
         write(START, &name, Some(&with_program(client, rest)))?;
      }
   }
   for (name, command) in texts(LINKS)? {
      if name.is_empty()
         && let Some(rest) = started_by(&command, launcher)
         && let Some(client) = client
      {
         let rest = rest.strip_prefix("-- ").unwrap_or(rest);
         write(LINKS, &name, Some(&with_program(client, rest)))?;
      }
   }
   Ok(())
}

pub fn forget_fonts(settings: &Path) -> io::Result<()> {
   for (name, file) in texts(FONTS)? {
      if is_inside(&file, settings) {
         unsafe { RemoveFontResourceW(wide(&file).as_ptr()) };
         write(FONTS, &name, None)?;
      }
   }
   Ok(())
}

fn started_by<'a>(command: &'a str, launcher: &Path) -> Option<&'a str> {
   let (program, rest) = command.strip_prefix('"')?.split_once('"')?;
   program
      .eq_ignore_ascii_case(&launcher.to_string_lossy())
      .then(|| rest.trim_start())
}

fn with_program(program: &Path, rest: &str) -> String {
   let command = format!("\"{}\" {rest}", program.display());
   command.trim_end().to_owned()
}

fn is_inside(file: &str, folder: &Path) -> bool {
   let plain = |path: &str| path.to_lowercase().replace('/', "\\");
   let folder = plain(&folder.to_string_lossy());
   let folder = folder.trim_end_matches('\\');
   !folder.is_empty()
      && plain(file)
         .strip_prefix(folder)
         .is_some_and(|rest| rest.starts_with('\\'))
}

fn worked(code: WIN32_ERROR) -> io::Result<()> {
   match code {
      ERROR_SUCCESS => Ok(()),
      code => Err(io::Error::from_raw_os_error(code.cast_signed())),
   }
}

fn texts(key: &str) -> io::Result<Vec<(String, String)>> {
   let mut open = ptr::null_mut();
   match unsafe {
      RegOpenKeyExW(
         HKEY_CURRENT_USER,
         wide(key).as_ptr(),
         0,
         KEY_QUERY_VALUE,
         &raw mut open,
      )
   } {
      ERROR_FILE_NOT_FOUND => return Ok(Vec::new()),
      code => worked(code)?,
   }
   let mut found = Vec::new();
   let mut name = vec![0_u16; LONGEST];
   let mut value = vec![0_u16; LONGEST];
   let result = (0..).try_for_each(|at| {
      let mut name_length = LONGEST as u32;
      let mut size = size_of_val(value.as_slice()) as u32;
      let mut kind = 0;
      value.fill(0);
      let code = unsafe {
         RegEnumValueW(
            open,
            at,
            name.as_mut_ptr(),
            &raw mut name_length,
            ptr::null(),
            &raw mut kind,
            value.as_mut_ptr().cast(),
            &raw mut size,
         )
      };
      match code {
         ERROR_SUCCESS if kind == REG_SZ => {
            let name = String::from_utf16_lossy(&name[..name_length as usize]);
            found.push((name, text(&value).to_string_lossy().into_owned()));
         },
         ERROR_SUCCESS | ERROR_MORE_DATA => {},
         code => return Err(code),
      }
      Ok(())
   });
   unsafe { RegCloseKey(open) };
   match result {
      Err(ERROR_NO_MORE_ITEMS) | Ok(()) => Ok(found),
      Err(code) => worked(code).map(|()| found),
   }
}

fn write(key: &str, name: &str, value: Option<&str>) -> io::Result<()> {
   let (key, name) = (wide(key), wide(name));
   let Some(value) = value.map(wide) else {
      return worked(unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) });
   };
   worked(unsafe {
      RegSetKeyValueW(
         HKEY_CURRENT_USER,
         key.as_ptr(),
         name.as_ptr(),
         REG_SZ,
         value.as_ptr().cast(),
         size_of_val(value.as_slice()) as u32,
      )
   })
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_commands_with_the_own_program_go_back() {
      let launcher = Path::new(r"C:\A\Velacord\velacord.exe");
      let client = Path::new(r"C:\A b\Discord.exe");
      for (command, rest) in [
         (
            r#""C:\A\Velacord\velacord.exe" -- --url -- "%1""#,
            Some(r#"-- --url -- "%1""#),
         ),
         (
            r#""c:\a\velacord\VELACORD.exe"  --start-inactive"#,
            Some("--start-inactive"),
         ),
         (r#""C:\A\Velacord\velacord.exe""#, Some("")),
         (r#""C:\A\Other\velacord.exe" --url"#, None),
         (r"C:\A\Velacord\velacord.exe --url", None),
         (r#""C:\A\Velacord\velacord.exe"#, None),
         ("", None),
      ] {
         assert_eq!(started_by(command, launcher), rest, "{command}");
      }
      assert_eq!(
         with_program(client, "-x \"%1\""),
         r#""C:\A b\Discord.exe" -x "%1""#
      );
      assert_eq!(with_program(client, ""), r#""C:\A b\Discord.exe""#);
   }

   #[test]
   fn only_fonts_inside_the_settings_are_ours() {
      let settings = Path::new(r"C:\Users\Ä\AppData\Local\VelacordData\");
      for (file, ours) in [
         (
            r"C:\Users\Ä\AppData\Local\VelacordData\storage\fonts\Ubuntu.ttf",
            true,
         ),
         ("c:/users/ä/appdata/local/velacorddata/x.ttf", true),
         (r"C:\Users\Ä\AppData\Local\VelacordDataOld\x.ttf", false),
         (r"C:\Users\Ä\AppData\Local\VelacordData", false),
         ("Ubuntu.ttf", false),
         ("", false),
      ] {
         assert_eq!(is_inside(file, settings), ours, "{file}");
      }
      assert!(!is_inside(r"\x.ttf", Path::new("")));
   }

   #[test]
   fn reads_the_computer_without_changing_it() {
      assert!(texts(r"Software\Velacord\missing key").unwrap().is_empty());
      let shell =
         texts(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders").unwrap();
      assert!(
         shell
            .iter()
            .any(|(name, folder)| name == "Desktop" && Path::new(folder).is_absolute())
      );
   }
}
