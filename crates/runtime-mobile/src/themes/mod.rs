mod live;
pub mod looks;
mod tables;

use std::{
   path::{
      Path,
      PathBuf,
   },
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
   },
   time::Instant,
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::mobile_theme::BASES;
use phoenix_themes::{
   ThemeSpec,
   load_active_spec,
   load_config,
   mobile::{
      Base,
      Painted,
      Rgba,
      from_rgba,
   },
};
use phoenix_wire::{
   HostCall,
   Value,
   decode_dispatch,
};
pub use tables::Off;
use tables::Tables;

use crate::{
   bridge::Action,
   host::{
      self,
      Event,
      Field,
   },
};

static TABLES: OnceLock<Result<Tables, Off>> = OnceLock::new();

static PAINTED: Mutex<Option<Painted>> = Mutex::new(None);

pub fn themes_dir(home: &Path) -> PathBuf {
   home.join("themes")
}

fn config_path(home: &Path) -> PathBuf {
   home.join("themes.json")
}

pub fn start(image: &'static Image<'static>, home: &Path) {
   let began = Instant::now();
   let found = Tables::find(image);
   let located = began.elapsed();
   let result = found.and_then(|tables| {
      let spec = load_active_spec(&themes_dir(home), &load_config(&config_path(home)));
      let painted = tables.map.paint(spec.as_slice());
      unsafe { tables.write(&painted.tables) };
      tables.swap(image)?;
      *PAINTED.lock().unwrap_or_else(PoisonError::into_inner) = Some(painted);
      Ok(tables)
   });
   match &result {
      Ok(_) => {
         log::info!(
            "themes: swapped the color tables (locate {:.1} ms, paint and swap {:.1} ms)",
            located.as_secs_f64() * 1000.0,
            began.elapsed().saturating_sub(located).as_secs_f64() * 1000.0
         );
      },
      Err(off) => log::warn!("themes: off, {off}"),
   }
   let _ = TABLES.set(result);
}

fn ready() -> Result<&'static Tables, Off> {
   match TABLES.get() {
      Some(Ok(tables)) => Ok(tables),
      Some(Err(off)) => Err(off.clone()),
      None => Err(Off::NotFound("Velacord has not started".to_owned())),
   }
}

pub fn show(layers: &[ThemeSpec]) -> Result<(), Off> {
   let tables = ready()?;
   let painted = tables.map.paint(layers);
   let shown = painted.tables.clone();
   *PAINTED.lock().unwrap_or_else(PoisonError::into_inner) = Some(painted);
   live::show(shown);
   Ok(())
}

pub fn tick() {
   if let Some(Ok(tables)) = TABLES.get() {
      live::tick(tables);
   }
}

pub fn observe(payload: &[u8]) {
   let (Some(Ok(tables)), Some(event)) = (
      TABLES.get(),
      host::table().and_then(|table| table.event(Event::Appearance)),
   ) else {
      return;
   };
   let [low, high] = event.to_le_bytes();
   if memchr::memmem::find(payload, &[3, 0, 0, 0, low, high]).is_none() {
      return;
   }
   let Ok(items) = decode_dispatch(payload) else {
      return;
   };
   for item in items {
      if let phoenix_wire::DispatchEvent::Host {
         event: got, args, ..
      } = item.event
         && got == event
         && let Some(&Value::Bool(dark)) = host::field(&args, Field::Dark)
      {
         live::appeared(tables, dark);
      }
   }
}

pub fn set_theme(frame: &[u8]) -> Action {
   let (Ok(tables), Some(host)) = (ready(), host::table()) else {
      return Action::Pass;
   };
   let (Some(dark_key), Some(background_key)) =
      (host.key(Field::Dark), host.key(Field::Background))
   else {
      return Action::Pass;
   };
   live::look_again();
   let Ok(mut call) = HostCall::decode(frame) else {
      return Action::Pass;
   };
   let Some(&Value::Bool(dark)) = call.args.field(dark_key) else {
      return Action::Pass;
   };
   if live::interim(dark) {
      return Action::Drop;
   }
   let Some(background) = call.args.field(background_key).cloned() else {
      return Action::Pass;
   };
   let Some(color) = argb(&background) else {
      return Action::Pass;
   };
   if stock_backgrounds(tables).any(|stock| near(stock, color)) {
      return Action::Pass;
   }
   let want_dark = luminance(color) < 0.5;
   let window = host.key(Field::WindowBackground);
   let bar_icons = [Field::LightBarIcons, Field::StatusBarLight].map(|field| host.key(field));
   let Value::Obj(fields) = &mut call.args else {
      return Action::Pass;
   };
   for (key, value) in fields {
      if Some(*key) == window {
         *value = background.clone();
      } else if (*key == dark_key || bar_icons.contains(&Some(*key)))
         && let Value::Bool(flag) = value
      {
         *flag = want_dark;
      }
   }
   Action::Replace(call.encode())
}

fn stock_backgrounds(tables: &Tables) -> impl Iterator<Item = u32> + '_ {
   let slot = tables.map.slot_of("background_base_lowest");
   tables
      .map
      .stock()
      .iter()
      .filter_map(move |table| table.get(slot?).copied())
      .map(|rgba: Rgba| from_rgba(rgba).to_argb_u32())
}

#[expect(
   clippy::cast_possible_truncation,
   clippy::cast_sign_loss,
   reason = "ARGB colors are 32-bit bit patterns"
)]
const fn argb(value: &Value) -> Option<u32> {
   match *value {
      Value::I32(color) => Some(color.cast_unsigned()),
      Value::I64(color) => Some(color as u32),
      _ => None,
   }
}

fn near(a: u32, b: u32) -> bool {
   a.to_be_bytes()
      .iter()
      .zip(b.to_be_bytes())
      .all(|(&x, y)| x.abs_diff(y) <= 1)
}

fn luminance(argb: u32) -> f64 {
   let [_, red, green, blue] = argb.to_be_bytes().map(f64::from);
   0.0722f64.mul_add(blue, 0.7152f64.mul_add(green, 0.2126 * red)) / 255.0
}

pub fn rendered() {
   live::rendered();
}

pub fn names_loaded() {
   live::names_loaded();
}

pub fn supported() -> bool {
   ready().is_ok()
}

pub enum Health {
   Off(Off),
   Ready {
      slots:         usize,
      dark:          usize,
      light:         usize,
      base:          Option<Base>,
      needs_restart: bool,
   },
}

pub fn health() -> Health {
   let tables = match ready() {
      Ok(tables) => tables,
      Err(off) => return Health::Off(off),
   };
   let written = PAINTED
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_ref()
      .map_or([0; BASES], |painted| {
         Base::ALL.map(|base| painted.coverage[base.index()].written)
      });
   let dark = Base::ALL
      .iter()
      .filter(|base| **base != Base::Light)
      .map(|base| written[base.index()])
      .max()
      .unwrap_or_default();
   Health::Ready {
      slots: tables.slots(),
      dark,
      light: written[Base::Light.index()],
      base: live::base(),
      needs_restart: live::needs_restart(),
   }
}

pub fn restart() -> Result<(), String> {
   #[cfg(target_os = "android")]
   return crate::install::restart();
   #[cfg(target_os = "ios")]
   {
      host::send(host::Method::UpdatesRestart, &[], Vec::new()).map_err(|err| err.to_string())?;
      live::restarted();
      Ok(())
   }
}
