use std::{
   fs::File,
   io::{
      self,
      Read as _,
   },
   path::Path,
   sync::{
      Arc,
      Mutex,
   },
   thread,
};

use phoenix_runtime::fetch::{
   self,
   Request,
};
use phoenix_themes::import::{
   self,
   MAX_THEME_BYTES,
};

use super::{
   actions::{
      click,
      click_apart,
   },
   chrome::{
      Button,
      Card,
      Hsla,
      Ui,
   },
   plugins::{
      GEAR,
      frame,
      grid,
   },
   raw::RawDiv,
};
use crate::{
   gpui_theme::{
      self,
      ThemeFile,
   },
   looks::{
      self,
      Owner,
   },
   mana_theme,
   modal,
   settings,
   switches::locked,
};

mod dialog;

static LAST: Mutex<Option<Result<String, String>>> = Mutex::new(None);

fn report(result: Result<String, String>) {
   match &result {
      Ok(done) => log::info!("velacord themes: {done}"),
      Err(err) => {
         log::warn!("velacord themes: {err}");
         phoenix_ui_desktop::toast(err);
      },
   }
   *locked(&LAST) = Some(result);
   settings::refresh();
}

fn is_active(file: &str) -> bool {
   looks::active_file().as_deref() == Some(file)
}

fn turn(file: &str, on: bool) -> Result<String, String> {
   if on {
      looks::apply_file(Owner::Settings, file)?;
      return Ok(format!("Theme {file} on"));
   }
   if !is_active(file) {
      return Ok(format!("Theme {file} is off"));
   }
   looks::clear_theme();
   Ok(format!("Theme {file} off"))
}

fn delete(file: &str) -> Result<String, String> {
   if is_active(file) {
      looks::clear_theme();
   }
   let forgotten = dialog::forget(file, || {
      import::delete(&looks::themes_dir(), file).map_err(|err| err.to_string())
   })?;
   match forgotten {
      Ok(()) => Ok(format!("Deleted {file}")),
      Err(err) => {
         Err(format!(
            "Deleted {file}, but its settings stay in themes.json for now: {err}"
         ))
      },
   }
}

fn save(name: &str, css: &[u8]) -> Result<String, String> {
   let theme = import::prepare(name, css).map_err(|err| format!("Not imported: {err}"))?;
   let replaced = import::save(&looks::themes_dir(), &theme).map_err(|err| err.to_string())?;
   let done = if replaced { "Updated" } else { "Imported" };
   Ok(format!("{done} {}", theme.file))
}

fn read_some(path: &Path) -> io::Result<Vec<u8>> {
   let mut bytes = Vec::new();
   let too_many = MAX_THEME_BYTES as u64 + 1;
   File::open(path)?.take(too_many).read_to_end(&mut bytes)?;
   Ok(bytes)
}

fn import_file() {
   let Some(path) = phoenix_ui_desktop::pick_path(&phoenix_ui_desktop::Pick::THEME) else {
      return;
   };
   let name = path.file_name().unwrap_or_default().to_string_lossy();
   let css = read_some(&path).map_err(|err| format!("Reading {name}: {err}"));
   report(css.and_then(|css| save(&name, &css)));
}

fn ask_for_link() {
   modal::open_prompt(modal::Prompt {
      title:     "Theme link (https://.../name.theme.css)".to_owned(),
      on_submit: Arc::new(|link| report(download(&link))),
   });
}

fn download(link: &str) -> Result<String, String> {
   let is_safe = |link: &str| link.starts_with("https://");
   if !is_safe(link) {
      return Err("Theme links must start with https://".to_owned());
   }
   let request = Request {
      url:              link.to_owned(),
      method:           "GET".to_owned(),
      headers:          Vec::new(),
      body:             None,
      follow_redirects: false,
   };
   let failed = |why: String| format!("Downloading the theme: {why}");
   let answer = fetch::send_within(request, is_safe).map_err(|err| failed(err.to_string()))?;
   if answer.status / 100 != 2 {
      return Err(failed(format!("HTTP {}", answer.status)));
   }
   save(link, &answer.body)
}

pub(super) fn draw(ui: &Ui, root: RawDiv) -> RawDiv {
   let supported = mana_theme::is_supported();
   let active = looks::active_file();
   let cards: Vec<RawDiv> = gpui_theme::list(&looks::themes_dir())
      .into_iter()
      .map(|theme| {
         let on = active.as_ref() == Some(&theme.file);
         card(ui, theme, supported.then_some(on))
      })
      .collect();
   let empty = "Import a .theme.css file or link, or put one in the themes folder.";
   root
      .with(tools(ui, supported))
      .with(grid(ui, "Themes", cards.len(), cards, empty))
}

fn tools(ui: &Ui, supported: bool) -> RawDiv {
   let buttons = ui.buttons(ui.row(6.0), [
      Button::small(
         "velacord-theme-import-file",
         "+ File",
         click_apart(import_file),
      )
      .primary(),
      Button::small("velacord-theme-import-url", "+ URL", click(ask_for_link)),
      Button::small(
         "velacord-theme-folder",
         "Open Folder",
         click_apart(|| gpui_theme::open_dir(&looks::themes_dir())),
      ),
   ]);
   let about = "One theme shows at a time. Turning it off brings back Discord's colors.";
   let row = ui
      .spread_row(10.0)
      .with_all(ui.text(about, ui.colors.muted, 13.0))
      .with(buttons);
   let line = |text: &str, color: Hsla| ui.text(text, color, 13.0);
   let unsupported = (!supported).then(|| {
      let text = "This Discord build can't be themed, so themes can be managed but not shown.";
      line(text, ui.colors.bad)
   });
   let last = locked(&LAST).clone().map(|last| {
      match last {
         Ok(done) => line(&done, ui.colors.good),
         Err(err) => line(&err, ui.colors.bad),
      }
   });
   let bar = ui.card(&Card {
      gap:   10.0,
      pad:   12.0,
      round: 10.0,
      line:  0.22,
   });
   bar.with(row)
      .with_all(unsupported.flatten())
      .with_all(last.flatten())
}

fn card(ui: &Ui, theme: ThemeFile, on: Option<bool>) -> RawDiv {
   let ThemeFile {
      file,
      name,
      description,
      author,
      settings,
   } = theme;
   let mut about = description.unwrap_or_default();
   let author = author.map(|author| format!("by {author}"));
   for part in author.iter().chain([&file]) {
      if !about.is_empty() {
         about.push_str(" · ");
      }
      about.push_str(part);
   }
   let name = phoenix_runtime::display::display_name(&name);
   let text = ui.titled((&name, 15.0), (&about, ui.colors.muted, 13.0), 6.0);

   let gear = settings.then(|| {
      let file = file.clone();
      let (icon, otherwise) = GEAR;
      let open = click_apart(move || dialog::open(&file));
      ui.icon_button(icon, otherwise, open)
   });
   let delete_id = format!("velacord-theme-delete-{file}");
   let switch_id = format!("velacord-theme-{file}");
   let file = Arc::<str>::from(file);
   let removed = Arc::clone(&file);
   let remove = click_apart(move || report(delete(&removed)));
   let row = ui.row(8.0).with_all(gear.flatten());
   let row = ui.buttons(
      row,
      [Button::small(&delete_id, "Delete", remove).critical()],
   );
   let switch = on.map(|on| {
      let run = Arc::new(move |on| {
         let file = Arc::clone(&file);
         thread::spawn(move || report(turn(&file, on)));
      });
      ui.switch(&switch_id, "", None, on, run)
   });
   frame(ui, text, row.with_all(switch))
}
