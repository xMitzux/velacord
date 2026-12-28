use std::{
   cell::Cell,
   collections::BTreeMap,
   ffi::c_void,
   mem,
   path::PathBuf,
   ptr,
   sync::{
      LazyLock,
      Mutex,
      OnceLock,
   },
};

use phoenix_hook::image::Image;
use phoenix_themes::{
   Color,
   ThemeConfig,
   ThemeMode,
};
use serde::Serialize;

mod colors;
mod raw;
mod saved;

use colors::{
   Look,
   Painted,
};
pub use colors::{
   OverGradient,
   VelacordPalette,
   bare_buttons,
   card_colors,
   color_to_argb,
   color_to_hsla,
   over_gradient,
   page_colors,
   soundboard_color,
   velacord_palette,
};
use raw::{
   Incoming,
   Places,
   Ring,
   Table,
   Theme,
};
pub use saved::{
   active_file,
   apply_file,
   forget_saved,
   load_persisted,
   quick_css,
   reload_active,
   restore_persisted,
   saved_shown,
   set_css,
   set_quick_css,
   set_theme_settings,
   show_saved,
   theme_settings,
};

use crate::{
   detour::{
      Original,
      function_at,
      guarded,
   },
   located::{
      LazyIndex,
      MANA_THEME,
   },
   modal::force_redraw,
   switches::{
      Flag,
      Number,
      locked,
   },
};

type SetGlobalFn = unsafe extern "C" fn(*mut c_void, *mut u8);
type SetWindowFn = unsafe extern "C" fn(usize, *mut u8, *mut c_void);
type SyncThemeFn = unsafe extern "C" fn(*mut c_void);
type SyncWindowsFn = unsafe extern "C" fn(*const c_void, *mut c_void) -> bool;

static PLACES: OnceLock<Places> = OnceLock::new();
static SET_GLOBAL: Original<SetGlobalFn> = Original::new();
static SET_WINDOW: Original<SetWindowFn> = Original::new();
static WAITING: Flag = Flag::off();
static RADIUS: Number = Number::new(f32::NAN);
static STATE: LazyLock<Mutex<State>> = LazyLock::new(Mutex::default);

thread_local! {
   static OWN_CALL: Cell<bool> = const { Cell::new(false) };
}

struct Base {
   theme:    Theme,
   table:    Table,
   mode:     ThemeMode,
   gradient: u8,
   colors:   Option<usize>,
}

impl Base {
   fn own_gradient(&self) -> Option<u8> {
      let none = self.theme.places().found.layout.gradient.none;
      (self.gradient != none).then_some(self.gradient)
   }

   fn unpainted(&self, ring: &mut Ring, table: &Table) -> Theme {
      let colors = self.colors.unwrap_or_else(|| ring.publish(table));
      self.theme.as_it_was(colors, self.gradient)
   }
}

struct State {
   home:    Option<PathBuf>,
   config:  ThemeConfig,
   look:    Option<Look>,
   by_css:  bool,
   watched: Option<saved::Watched>,
   round:   u64,
   base:    Option<Base>,
   worn:    bool,
   table:   Option<Table>,
   mode:    ThemeMode,
   ring:    Ring,
   radius:  Option<f32>,
}

impl Default for State {
   fn default() -> Self {
      Self {
         home:    None,
         config:  ThemeConfig::default(),
         look:    None,
         by_css:  false,
         watched: None,
         round:   0,
         base:    None,
         worn:    false,
         table:   None,
         mode:    ThemeMode::Dark,
         ring:    Ring::default(),
         radius:  None,
      }
   }
}

impl State {
   fn wear(&mut self, look: Option<Look>) {
      let mode = self.base.as_ref().map_or(self.mode, |base| base.mode);
      set_radius(look.as_ref().and_then(|look| look.radius(mode)));
      self.look = look;
   }

   fn drawn(&mut self, painted: Painted) {
      colors::show(&painted.table);
      self.table = Some(painted.table);
      self.mode = painted.mode;
      self.worn = painted.own;
   }
}

fn set_radius(scale: Option<f32>) -> Option<f32> {
   let scale = scale.filter(|scale| scale.is_finite());
   RADIUS.set(scale.unwrap_or(f32::NAN));
   scale
}

#[must_use]
pub fn radius_scale() -> Option<f32> {
   Some(RADIUS.get()).filter(|scale| scale.is_finite())
}

pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   if let Err(err) = hook(image, ix) {
      log::warn!("mana theme: {err}, Discord keeps its own colors");
   }
}

fn hook(image: &Image<'static>, ix: &LazyIndex<'_>) -> Result<(), String> {
   let found = MANA_THEME.get(ix)?;
   let places = Places::checked(found)?;
   if guarded(|| raw::finds_colors(function_at(found.colors.get_mut), found.colors.size))
      != Some(true)
   {
      return Err(format!(
         "the color lookup @ {:#x} failed its test",
         found.colors.get_mut
      ));
   }
   PLACES.get_or_init(|| places);
   if !unsafe { SET_GLOBAL.at_entry(image, found.set.global, global_set, "mana theme") } {
      return Ok(());
   }
   if let Some(set_window) = found.set.window {
      unsafe { SET_WINDOW.at_entry(image, set_window, window_set, "mana theme of a window") };
   } else {
      log::warn!("mana theme: windows with their own theme keep Discord's colors");
   }
   log::info!(
      "mana theme: hooked set_global @ {:#x} (size {:#x}, colors {:#x}, get_mut {:#x})",
      found.set.global,
      found.theme.size,
      found.colors.size,
      found.colors.get_mut
   );
   Ok(())
}

fn hooked() -> Option<&'static Places> {
   PLACES.get().filter(|_| SET_GLOBAL.is_hooked())
}

#[must_use]
pub fn is_supported() -> bool {
   hooked().is_some() && (crate::modal::hooked() || crate::settings::hooked())
}

fn redraw_with_theme() {
   if hooked().is_some() {
      WAITING.turn(true);
      force_redraw();
   }
}

fn request_apply() {
   redraw_with_theme();
   crate::backdrop::check_soon();
}

#[must_use]
pub fn background_shader() -> bool {
   locked(&STATE).look.as_ref().is_some_and(|look| look.shader)
}

pub fn backdrop_changed() {
   if background_shader() {
      redraw_with_theme();
   }
}

#[must_use]
pub fn read_token(name: &str) -> Option<Color> {
   locked(&STATE).table.as_ref()?.color(name)
}

#[derive(Serialize)]
pub struct DebugTokens {
   pub supported: bool,
   pub mode:      &'static str,
   pub active:    Option<String>,
   pub tokens:    BTreeMap<String, String>,
}

#[must_use]
pub fn debug_tokens(requested: Option<&[String]>) -> DebugTokens {
   const USUAL: [&str; 15] = [
      "background-base-lowest",
      "background-base-lower",
      "background-base-low",
      "background-surface-high",
      "background-surface-higher",
      "background-brand",
      "text-default",
      "text-strong",
      "text-muted",
      "text-brand",
      "border-subtle",
      "border-normal",
      "button-filled-brand-background",
      "button-filled-brand-text",
      "chat-input-container-background",
   ];
   let wanted = match requested {
      Some(names) if !names.is_empty() => names.iter().map(String::as_str).collect(),
      _ => USUAL.to_vec(),
   };
   let state = locked(&STATE);
   let color = |name: &str| state.table.as_ref()?.color(name);
   let tokens = wanted
      .into_iter()
      .filter_map(|name| Some((name.to_owned(), color(name)?.to_hex())))
      .collect();
   DebugTokens {
      supported: is_supported(),
      mode: match state.mode {
         ThemeMode::Dark => "dark",
         ThemeMode::Light => "light",
      },
      active: state.config.active.clone(),
      tokens,
   }
}

unsafe fn give_to_discord(app: *mut c_void, theme: *mut u8) {
   let outer = OWN_CALL.replace(true);
   unsafe { SET_GLOBAL.function()(app, theme) };
   OWN_CALL.set(outer);
}

pub(crate) unsafe fn flush_pending(app: *mut c_void) {
   if app.is_null() || !WAITING.is_on() {
      return;
   }
   let Some(places) = hooked() else {
      return;
   };
   if !WAITING.turn(false) {
      return;
   }
   match guarded(restyle) {
      Some(Some(theme)) => unsafe { give_everywhere(places, app, theme) },
      Some(None) => {},
      None => log::error!("mana theme: the new colors panicked"),
   }
}

unsafe fn give_everywhere(places: &Places, app: *mut c_void, theme: Theme) {
   let sync_theme: SyncThemeFn = function_at(places.found.sync.theme);
   let sync_windows: SyncWindowsFn = function_at(places.found.sync.pool);
   let outer = OWN_CALL.replace(true);
   unsafe {
      give_to_discord(app, theme.given_away().start());
      sync_theme(app);
      sync_windows(ptr::null(), app);
   }
   OWN_CALL.set(outer);
   force_redraw();
}

fn restyle() -> Option<Theme> {
   let mut state = locked(&STATE);
   let State {
      base,
      look,
      ring,
      worn,
      radius,
      ..
   } = &mut *state;
   let base = base.as_ref()?;
   let gradient = base.own_gradient();
   let painted = colors::paint(look.as_ref(), &base.table, base.mode);
   let gradient = colors::keep_gradient(look.as_ref(), base.mode, gradient);
   let extras_changed = colors::remember_extras(look.as_ref(), base.mode);
   let new_radius = set_radius(painted.radius);
   let radius_changed = *radius != new_radius;
   *radius = new_radius;

   let theme = if radius_changed {
      let nudge = painted
         .table
         .slightly_off(base.theme.places().found.colors.size);
      *worn = true;
      WAITING.turn(true);
      return Some(base.theme.painted(ring.publish(&nudge), gradient));
   } else if painted.own {
      Some(base.theme.painted(ring.publish(&painted.table), gradient))
   } else if *worn {
      Some(base.unpainted(ring, &painted.table))
   } else {
      None
   };
   state.drawn(painted);
   drop(state);
   if theme.is_none() && extras_changed {
      force_redraw();
   }
   theme
}

unsafe fn dress(places: &'static Places, incoming: Incoming<'_>) -> Option<(Theme, bool)> {
   let Some(table) = (unsafe { incoming.table(places) }) else {
      let mut state = locked(&STATE);
      state.table = None;
      state.worn = false;
      colors::forget();
      set_radius(None);
      let old = state.base.take();
      drop(state);
      drop(old);
      return None;
   };
   let mut theme = unsafe { Theme::kept(places, incoming) };
   let mode = colors::mode_of(&table);

   let mut state = locked(&STATE);
   let State {
      base, look, ring, ..
   } = &mut *state;
   let ours = incoming.is_ours(places, ring);
   let switched = !ours && base.is_some();
   let old = match base {
      Some(base) if ours => {
         theme.take_filter_of(&mut base.theme);
         Some(mem::replace(&mut base.theme, theme))
      },
      _ => {
         let new = Base {
            theme,
            table,
            mode,
            gradient: incoming.gradient,
            colors: incoming.fixed_colors(),
         };
         base.replace(new).map(|old| old.theme)
      },
   };
   let base = base.as_ref()?;
   let painted = colors::paint(look.as_ref(), &base.table, base.mode);
   set_radius(painted.radius);
   let gradient = colors::keep_gradient(look.as_ref(), base.mode, base.own_gradient());
   colors::remember_extras(look.as_ref(), base.mode);
   let dressed = if painted.own {
      Some(base.theme.painted(ring.publish(&painted.table), gradient))
   } else {
      ours.then(|| base.unpainted(ring, &painted.table))
   };
   state.drawn(painted);
   WAITING.turn(false);
   drop(state);
   drop(old);
   dressed.map(|theme| (theme, switched))
}

unsafe extern "C" fn global_set(app: *mut c_void, incoming: *mut u8) {
   let places = PLACES
      .get()
      .filter(|_| !incoming.is_null() && !OWN_CALL.get());
   let dressed = places.and_then(|places| {
      let dressed = guarded(|| unsafe { dress(places, places.incoming(incoming)) });
      if dressed.is_none() {
         log::error!("mana theme: Discord's new colors panicked");
      }
      Some((places, dressed??))
   });
   unsafe {
      if let Some((places, (theme, switched))) = dressed {
         places.drop_theme(incoming);
         give_to_discord(app, theme.given_away().start());
         if switched {
            request_apply();
         }
      } else {
         give_to_discord(app, incoming);
      }
   }
}

unsafe fn dress_window(places: &'static Places, theme: *mut u8) {
   let incoming = unsafe { places.incoming(theme) };
   let Some(table) = (unsafe { incoming.table(places) }) else {
      return;
   };
   let mut state = locked(&STATE);
   let State {
      base, look, ring, ..
   } = &mut *state;
   let (table, mode) = match base {
      Some(base) if incoming.is_ours(places, ring) => (base.table.clone(), base.mode),
      _ => {
         let mode = colors::mode_of(&table);
         (table, mode)
      },
   };
   let painted = colors::paint(look.as_ref(), &table, mode);
   if !painted.own {
      return;
   }
   let over = look.as_ref().and_then(|look| look.over_gradient(mode));
   let kept = unsafe { Theme::kept(places, incoming) };
   let own = kept.painted(
      ring.publish(&painted.table),
      over.map(|_| incoming.gradient),
   );
   drop(state);
   drop(kept);
   unsafe { own.replace(theme) };
}

unsafe extern "C" fn window_set(index: usize, theme: *mut u8, app: *mut c_void) {
   if let Some(places) = PLACES.get()
      && !theme.is_null()
      && !OWN_CALL.get()
      && guarded(|| unsafe { dress_window(places, theme) }).is_none()
   {
      log::error!("mana theme: the colors of a window panicked");
   }
   unsafe { SET_WINDOW.function()(index, theme, app) };
}

#[cfg(test)]
mod tests {
   use std::{
      fs,
      sync::MutexGuard,
      thread,
   };

   use phoenix_themes::{
      Picked,
      ThemeSpec,
      load_config,
      save_config,
   };
   use serde_json::json;

   use super::{
      raw::tests::{
         Discord,
         places,
      },
      saved::{
         look_again,
         worn_file,
      },
      *,
   };

   struct Home {
      path:  PathBuf,
      _turn: MutexGuard<'static, ()>,
   }

   impl Home {
      fn new(name: &str) -> Self {
         static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
         let turn = locked(&ONE_AT_A_TIME);
         let folder = format!("velacord-{name}-{}", std::process::id());
         let own = Self {
            path:  std::env::temp_dir().join(folder),
            _turn: turn,
         };
         own.clear();
         fs::create_dir_all(own.themes()).expect("themes folder");
         own
      }

      fn themes(&self) -> PathBuf {
         self.path.join("themes")
      }

      fn write(&self, file: &str, text: &str) {
         fs::write(self.themes().join(file), text).expect("theme file");
      }

      fn apply(&self, file: &str) {
         assert_eq!(apply_file(&self.themes(), file), Ok(true));
      }

      fn choose(&self, file: &str) {
         let config = ThemeConfig {
            active: Some(file.to_owned()),
            ..ThemeConfig::default()
         };
         save_config(&self.path.join("themes.json"), &config).expect("themes.json");
      }

      fn saved(&self) -> ThemeConfig {
         load_config(&self.path.join("themes.json"))
      }

      fn clear(&self) {
         let round = locked(&STATE).round;
         let fresh = State {
            round: round + 1,
            ..State::default()
         };
         drop(mem::replace(&mut *locked(&STATE), fresh));
         show_saved(true);
         set_radius(None);
         if self.path.exists() {
            fs::remove_dir_all(&self.path).expect("empty test folder");
         }
      }
   }

   impl Drop for Home {
      fn drop(&mut self) {
         self.clear();
      }
   }

   fn radius(scale: &str) -> String {
      format!(":root {{ --radius-scale: {scale}; }}")
   }

   #[test]
   fn a_reload_shows_the_edit_and_keeps_the_last_good_theme() {
      let home = Home::new("reload");
      let theme = |radius: &str, color: &str| {
         json!({
            "name": "Live",
            "radius_scale": radius.parse::<f32>().expect("number"),
            "tokens": { "background-base-low": color },
         })
         .to_string()
      };
      home.write("live.theme.json", &theme("1.25", "#111111"));
      home.apply("live.theme.json");
      assert_eq!(radius_scale(), Some(1.25));

      home.write("live.theme.json", &theme("1.75", "#222222"));
      assert_eq!(reload_active(), Ok(Some(true)));
      assert_eq!(radius_scale(), Some(1.75));

      home.write("live.theme.json", "{ not finished");
      assert!(reload_active().is_err());
      assert_eq!(radius_scale(), Some(1.75));

      home.write("live.theme.css", &radius("1.3"));
      home.apply("live.theme.css");
      assert_eq!(radius_scale(), Some(1.3));
      for nothing in ["", " \n"] {
         home.write("live.theme.css", nothing);
         assert!(reload_active().is_err());
         assert_eq!(radius_scale(), Some(1.3));
      }

      assert!(set_css(&radius("1.4")));
      assert_eq!(reload_active(), Ok(None));
      assert_eq!(radius_scale(), Some(1.4));
   }

   #[test]
   fn an_edited_file_is_read_once_it_stays_the_same() {
      let home = Home::new("watch");
      let look = || {
         let (watched, round) = worn_file().expect("a watched theme");
         look_again(&watched, round);
         radius_scale()
      };
      home.write("auto.theme.css", &radius("1.1"));
      home.apply("auto.theme.css");
      assert_eq!(look(), Some(1.1));
      home.write("auto.theme.css", &(radius("1.9") + "/* longer */"));
      assert_eq!(look(), Some(1.1));
      assert_eq!(look(), Some(1.9));

      home.write("auto.theme.css", "");
      assert_eq!(look(), Some(1.9));
      assert_eq!(look(), Some(1.9));
      let (watched, round) = worn_file().expect("still watched");
      look_again(&watched, round - 1);
      assert_eq!(radius_scale(), Some(1.9));

      home.write(
         "auto.theme.css",
         &(radius("1.5") + "/* longer than before */"),
      );
      assert_eq!(look(), Some(1.9));
      let (watched, round) = worn_file().expect("a changed theme");
      look_again(&watched, round - 1);
      assert_eq!(radius_scale(), Some(1.9));
      assert_eq!(look(), Some(1.5));
   }

   #[test]
   fn quick_css_lies_over_the_theme_and_is_saved() {
      let home = Home::new("quick");
      home.write(
         "base.theme.css",
         ":root { --bg-primary: #10141e; --radius-scale: 1.2; }",
      );
      home.choose("base.theme.css");
      load_persisted(&home.path);
      assert_eq!(radius_scale(), Some(1.2));

      let quick = radius("1.8");
      assert_eq!(set_quick_css(&quick), Ok(()));
      assert_eq!((quick_css(), radius_scale()), (quick.clone(), Some(1.8)));
      let saved = home.saved();
      assert_eq!(saved.active.as_deref(), Some("base.theme.css"));
      assert_eq!(saved.quick_css, quick);

      assert!(set_css(&radius("0.7")));
      assert_eq!(set_quick_css(&radius("2.0")), Ok(()));
      assert_eq!(radius_scale(), Some(0.7));
      assert_eq!(home.saved().quick_css, radius("2.0"));
   }

   #[test]
   fn a_hidden_theme_stays_saved_and_comes_back() {
      let home = Home::new("hidden");
      home.write("base.theme.css", &radius("1.2"));
      home.choose("base.theme.css");

      assert!(show_saved(false));
      assert!(!show_saved(false));
      load_persisted(&home.path);
      assert_eq!(radius_scale(), None);
      assert_eq!(set_quick_css(&radius("1.6")), Ok(()));
      assert_eq!(radius_scale(), None);
      assert_eq!(home.saved().active.as_deref(), Some("base.theme.css"));

      assert!(show_saved(true));
      restore_persisted();
      assert_eq!(radius_scale(), Some(1.6));

      assert!(show_saved(false));
      restore_persisted();
      assert_eq!(radius_scale(), None);
      assert_eq!(home.saved().active.as_deref(), Some("base.theme.css"));
   }

   #[test]
   fn a_forgotten_theme_leaves_the_file() {
      let home = Home::new("forget");
      home.write("base.theme.css", &radius("1.2"));
      home.choose("base.theme.css");
      load_persisted(&home.path);
      assert_eq!(active_file().as_deref(), Some("base.theme.css"));
      forget_saved();
      assert_eq!(active_file(), None);
      assert_eq!(home.saved().active, None);
   }

   #[test]
   fn changes_made_together_are_all_saved() {
      let home = Home::new("together");
      load_persisted(&home.path);
      for round in 0..20 {
         let css = radius(&format!("1.{round}"));
         let picked = Picked::from([("speed".to_owned(), json!(round))]);
         thread::scope(|scope| {
            scope.spawn(|| set_quick_css(&css).expect("quick css"));
            scope.spawn(|| set_theme_settings("a.theme.css", picked.clone()).expect("settings"));
         });
         let saved = home.saved();
         assert_eq!(
            (saved.picked("a.theme.css"), saved.quick_css),
            (picked, css)
         );
      }
   }

   #[test]
   fn nothing_is_saved_without_a_home() {
      let _home = Home::new("homeless");
      assert!(set_quick_css("").is_err());
      assert!(set_theme_settings("a.theme.css", Picked::new()).is_err());
   }

   #[test]
   fn a_change_of_the_extra_colors_is_told_once() {
      let _home = Home::new("extras");
      let look = Look::of(&ThemeSpec::parse_css(
         ":root { --velacord-soundboard: #102030; }",
      ));
      let is_new = |look: Option<&Look>| colors::remember_extras(look, ThemeMode::Dark);
      is_new(None);
      assert!(is_new(look.as_ref()));
      assert!(!is_new(look.as_ref()));
      assert!(is_new(None));
   }

   fn low(theme: Theme) -> Option<Color> {
      let places = theme.places();
      let mut bytes = theme.given_away();
      let shown = unsafe { places.incoming(bytes.start()) };
      let color =
         unsafe { shown.table(places) }.and_then(|table| table.color("background-base-low"));
      unsafe { places.drop_theme(bytes.start()) };
      color
   }

   #[test]
   fn discords_theme_is_painted_and_given_back() {
      const PLAIN: Color = Color::rgb(0x11, 0x11, 0x11);
      const OWN: Color = Color::rgb(1, 2, 3);
      let _home = Home::new("paint");
      let places = places();
      let mut discord = Discord::theme();
      let start = discord.start();
      let set = || unsafe { dress(places, places.incoming(start)) };

      assert!(set().is_none());
      assert_eq!(discord.held(), [2, 2]);
      assert_eq!(read_token("background-base-low"), Some(PLAIN));
      assert_eq!(page_colors()[2], 0xFF11_1111);
      assert!(restyle().is_none());

      assert!(set_css(":root { --background-base-low: #010203; }"));
      assert_eq!(restyle().and_then(low), Some(OWN));
      assert_eq!(page_colors()[2], 0xFF01_0203);
      let (theme, switched) = set().expect("painted at once");
      assert!(switched);
      assert_eq!(low(theme), Some(OWN));

      assert!(!set_css(""));
      assert_eq!(restyle().and_then(low), Some(PLAIN));
      assert!(restyle().is_none());

      assert!(set_css(&radius("1.5")));
      WAITING.turn(false);
      let nudged = restyle().and_then(low).expect("a nudge");
      assert!(nudged != PLAIN && WAITING.is_on());
      assert_eq!(restyle().and_then(low), Some(PLAIN));
      assert!(restyle().is_none());
      assert_eq!(discord.held(), [2, 2]);

      discord.break_colors();
      assert!(set().is_none());
      assert_eq!(discord.held(), [1, 1]);
      assert_eq!((page_colors(), radius_scale()), ([0; 3], None));
   }

   #[test]
   fn our_own_theme_coming_back_keeps_discords_colors() {
      let _home = Home::new("again");
      let places = places();
      let mut discord = Discord::theme();
      assert!(set_css(":root { --background-base-low: #010203; }"));
      let (theme, switched) =
         unsafe { dress(places, places.incoming(discord.start())) }.expect("painted");
      assert!(!switched);
      let mut again = theme.given_away();
      assert!(!set_css(""));
      let (back, switched) =
         unsafe { dress(places, places.incoming(again.start())) }.expect("unpainted");
      assert!(!switched);
      assert_eq!(low(back), Some(Color::rgb(0x11, 0x11, 0x11)));
      unsafe { places.drop_theme(again.start()) };
      drop(locked(&STATE).base.take());
      assert_eq!(discord.held(), [1, 1]);
   }

   #[test]
   fn the_theme_of_a_window_is_replaced_in_place() {
      let _home = Home::new("window");
      let places = places();
      let mut discord = Discord::theme();
      let start = discord.start();
      let shown = || {
         let table = unsafe { places.incoming(start).table(places) };
         table.and_then(|table| table.color("background-base-low"))
      };
      unsafe { dress_window(places, start) };
      assert_eq!(shown(), Some(Color::rgb(0x11, 0x11, 0x11)));
      assert_eq!(discord.held(), [1, 1]);
      assert!(set_css(":root { --background-base-low: #010203; }"));
      unsafe { dress_window(places, start) };
      assert_eq!(shown(), Some(Color::rgb(1, 2, 3)));
      assert_eq!(discord.held(), [1, 0]);
   }
}
