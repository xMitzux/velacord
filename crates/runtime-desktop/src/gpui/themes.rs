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
   THEME_LIMIT,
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
   raw::BareBox,
};
use crate::{
   looks::{
      self,
      Owner,
   },
   mana_theme,
   modal,
   settings,
   switches::locked,
   window_theme::{
      self,
      ThemeCard,
   },
};

mod dialog;

static LAST: Mutex<Option<Result<String, String>>> = Mutex::new(None);

fn report(result: Result<String, String>) {
   match &result {
      Ok(done) => log::info!("themes command: {done}"),
      Err(err) => {
         log::warn!("trouble with the themes command: {err}");
         phoenix_ui_desktop::toast(err);
      },
   }
   *locked(&LAST) = Some(result);
   settings::refresh();
}

fn is_active(file: &str) -> bool {
   looks::file_in_use().as_deref() == Some(file)
}

fn turn(file: &str, on: bool) -> Result<String, String> {
   if on {
      looks::use_file(Owner::Settings, file)?;
      return Ok(format!("{file} is switched on"));
   }
   if !is_active(file) {
      return Ok(format!("{file} is turned off"));
   }
   looks::forget_theme();
   Ok(format!("{file} is switched off"))
}

fn delete(file: &str) -> Result<String, String> {
   if is_active(file) {
      looks::forget_theme();
   }
   let forgotten = dialog::forget(file, || {
      import::delete(&looks::theme_folder(), file).map_err(|err| err.to_string())
   })?;
   match forgotten {
      Ok(()) => Ok(format!("Deleted {file}")),
      Err(err) => {
         Err(format!(
            "{file} is gone, but themes.json still has its settings for now: {err}"
         ))
      },
   }
}

fn save(name: &str, css: &[u8]) -> Result<String, String> {
   let theme =
      import::prepare(name, css).map_err(|err| format!("The import didn't work: {err}"))?;
   match import::save(&looks::theme_folder(), &theme) {
      Ok(true) => Ok(format!("Updated {}", theme.file)),
      Ok(false) => Ok(format!("Imported {}", theme.file)),
      Err(err) => Err(err.to_string()),
   }
}

fn read_some(path: &Path) -> io::Result<Vec<u8>> {
   let mut bytes = Vec::new();
   let too_many = THEME_LIMIT as u64 + 1;
   File::open(path)?.take(too_many).read_to_end(&mut bytes)?;
   Ok(bytes)
}

fn import_file() {
   let Some(path) = phoenix_ui_desktop::choose_path(&phoenix_ui_desktop::Pick::THEME) else {
      return;
   };
   let name = path.file_name().unwrap_or_default().to_string_lossy();
   let css = read_some(&path).map_err(|err| format!("Reading {name}: {err}"));
   report(css.and_then(|css| save(&name, &css)));
}

fn ask_for_link() {
   modal::ask_for_text("Address of a theme file, ending in .theme.css", |link| {
      report(download(&link));
   });
}

fn download(link: &str) -> Result<String, String> {
   const SAFE: &str = "https://";
   if !link.starts_with(SAFE) {
      return Err(format!("Theme links must start with {SAFE}"));
   }
   let request = Request {
      method:    "GET".to_owned(),
      url:       link.to_owned(),
      headers:   Vec::new(),
      body:      None,
      redirects: false,
   };
   let css = match fetch::send_checked(request, |link| link.starts_with(SAFE)) {
      Ok(answer) if answer.status / 100 == 2 => Ok(answer.body),
      Ok(answer) => Err(format!("HTTP {}", answer.status)),
      Err(err) => Err(err.to_string()),
   };
   save(
      link,
      &css.map_err(|why| format!("The theme couldn't be downloaded: {why}"))?,
   )
}

pub(super) fn draw(ui: &Ui, root: BareBox) -> BareBox {
   let supported = mana_theme::is_supported();
   let active = looks::file_in_use();
   let cards: Vec<BareBox> = window_theme::list(&looks::theme_folder())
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

fn tools(ui: &Ui, supported: bool) -> BareBox {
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
         click_apart(|| window_theme::show_directory(&looks::theme_folder())),
      ),
   ]);
   let about = "Only one theme is on at a time. Without one, Discord's own colors are back.";
   let row = ui
      .spread_row(10.0)
      .with_all(ui.text(about, ui.colors.muted, 13.0))
      .with(buttons);
   let line = |text: &str, color: Hsla| ui.text(text, color, 13.0);
   let unsupported = (!supported).then(|| {
      let text = "Themes don't show on this Discord build. You can still manage them.";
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

fn card(ui: &Ui, theme: ThemeCard, on: Option<bool>) -> BareBox {
   let ThemeCard {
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
      ui.button_with_icon(icon, otherwise, open)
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
