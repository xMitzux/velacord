mod design;
mod on_dark;
mod picture;
mod theme;
mod window;

use design::{
   Area,
   Behind,
   Can,
   Design,
   PRESETS,
   Preset,
   parsed,
};
use picture::Blend;
use theme::Kept;
use velacord_sdk::{
   Spot,
   app,
   commands,
   commands::{
      Call,
      Slash,
   },
   glass::{
      self,
      DiscordTheme,
   },
   looks::{
      self,
      Look,
      LookTrouble,
   },
   options::{
      self,
      OptionRow,
   },
   screen::{
      self,
      Fixed as _,
      Fixture,
      Slot,
   },
   store,
   view::{
      Button,
      ButtonLook,
      Part,
      Touch,
   },
};
use window::{
   Colored,
   OWN,
   Window,
};

const DESIGN_KEY: &str = "design";
const OFF_KEY: &str = "off";
const THEME_KEY: &str = "discordTheme";
const OPEN: &str = "open";
const PANEL_BUTTON: &str = "panelButton";
const REDRAW_MS: u32 = 60;
const FIRST_FRAMES_MS: u32 = 4_000;
const ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><defs><mask id="cut"><rect width="24" height="24" fill="#fff"/><rect x="8.2" y="8.2" width="14.6" height="14.6" rx="5" fill="#000"/></mask></defs><rect x="2" y="2" width="14" height="14" rx="4.4" mask="url(#cut)"/><rect x="10" y="10" width="11" height="11" rx="3.4" fill="none" stroke="#000" stroke-width="2"/></svg>"##;

#[derive(Clone, Copy, Debug, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Command,
   Button,
   Window,
   Look,
   Undo,
   Switch,
   Behind,
   Choose,
   Tint,
   First,
   Middle,
   Last,
   Blur,
   Dim,
   Color,
   Corners,
   Soft,
   Bend,
   Light,
   Line,
   Servers,
   Channels,
   Chat,
   Members,
   MessageBox,
   Menus,
   Windows,
}

impl Hook {
   const fn of_area(area: Area) -> Self {
      match area {
         Area::Servers => Self::Servers,
         Area::Channels => Self::Channels,
         Area::Chat => Self::Chat,
         Area::Members => Self::Members,
         Area::MessageBox => Self::MessageBox,
         Area::Menus => Self::Menus,
         Area::Windows => Self::Windows,
      }
   }

   fn area(self) -> Option<Area> {
      Area::ALL
         .into_iter()
         .find(|area| Self::of_area(*area) == self)
   }

   const fn of_color(of: Colored) -> Self {
      match of {
         Colored::Tint => Self::Tint,
         Colored::Blend(0) => Self::First,
         Colored::Blend(1) => Self::Middle,
         Colored::Blend(_) => Self::Last,
      }
   }

   const fn color(self) -> Option<Colored> {
      match self {
         Self::Tint => Some(Colored::Tint),
         Self::First => Some(Colored::Blend(0)),
         Self::Middle => Some(Colored::Blend(1)),
         Self::Last => Some(Colored::Blend(2)),
         _ => None,
      }
   }
}

struct State {
   design:  Design,
   on:      bool,
   before:  Option<(Design, bool)>,
   sliding: Option<Hook>,
   window:  Option<Window>,
   worn:    Vec<Look>,
   drawing: bool,
   waiting: bool,
   can:     Can,
   theme:   Blend,
   kept:    Option<Kept>,
}

velacord_sdk::memory! {
   static BUTTON: Fixture = Fixture::new(Slot::AccountActions, Hook::Button as u32);
   STATE: State = State {
      design:        Design::untouched(),
      on:            true,
      before:        None,
      sliding:       None,
      window:        None,
      worn:          Vec::new(),
      drawing:       false,
      waiting:       false,
      can:     Can {
         bend:         true,
         show_desktop: true,
      },
      theme:         Kept::unknown().blend(),
      kept:          None,
   };
}

fn button_look() -> Part {
   Part::from(Button::new("Glass UI", ButtonLook::Symbol).drawn(ICON))
}

fn show_button() {
   BUTTON.show(options::switched_on(PANEL_BUTTON, true), button_look);
}

fn paint_picture(design: &Design, theme: &Blend) -> Result<(), LookTrouble> {
   let (Some(blend), Some(file)) = (design.blend(theme), design.picture_file(theme)) else {
      return Ok(());
   };
   if store::files().contains(&file) {
      return Ok(());
   }
   store::save_file(&file, &picture::gradient(&blend))
      .map_err(|why| LookTrouble::Failed(why.name().to_owned()))
}

fn dressed(design: &Design, can: Can, theme: &Blend) -> Result<Vec<Look>, LookTrouble> {
   paint_picture(design, theme)?;
   Ok(vec![
      looks::style(&design.css())?,
      looks::furnish(&design.room())?,
      glass::glaze(&design.pane(can, theme))?,
   ])
}

fn draw() {
   let fresh = STATE.with_borrow(|state| {
      if state.on {
         dressed(&state.design, state.can, &state.theme)
      } else {
         Ok(Vec::new())
      }
   });
   match fresh {
      Ok(fresh) => {
         let old = STATE.with_borrow_mut(|state| std::mem::replace(&mut state.worn, fresh));
         drop(old);
      },
      Err(LookTrouble::OtherSystem) => screen::toast("Glass UI only works on Windows"),
      Err(LookTrouble::Failed(why)) => {
         app::warn(&format!("glass-ui: the look wasn't put on: {why}"));
         screen::toast("This look couldn't be turned on");
      },
   }
}

fn keep() {
   STATE.with_borrow(|state| {
      store::keep(DESIGN_KEY, &state.design);
      store::keep(OFF_KEY, &!state.on);
   });
}

fn forget_pictures() {
   let used = STATE.with_borrow(|state| {
      state
         .before
         .iter()
         .map(|(design, _)| design)
         .chain([&state.design])
         .flat_map(|design| [design.picture.clone(), design.picture_file(&state.theme)])
         .flatten()
         .collect::<Vec<_>>()
   });
   for file in store::files() {
      if !used.contains(&file) {
         store::delete_file(&file);
      }
   }
}

async fn draw_soon() {
   let is_busy = STATE.with_borrow_mut(|state| {
      state.waiting = state.drawing;
      std::mem::replace(&mut state.drawing, true)
   });
   if is_busy {
      return;
   }
   loop {
      draw();
      app::sleep(REDRAW_MS).await;
      let again = STATE.with_borrow_mut(|state| {
         state.drawing = std::mem::take(&mut state.waiting);
         state.drawing
      });
      if !again {
         break;
      }
   }
   keep();
   forget_pictures();
}

fn follow(sliders: bool) {
   STATE.with_borrow_mut(|state| {
      if let Some(mut window) = state.window.take() {
         window.follow(state, sliders);
         state.window = Some(window);
      }
   });
}

async fn change(with: impl FnOnce(&mut Design)) {
   STATE.with_borrow_mut(|state| {
      state.before = Some((state.design.clone(), state.on));
      state.sliding = None;
      state.on = true;
      with(&mut state.design);
   });
   follow(true);
   draw_soon().await;
}

async fn slide(hook: Hook, text: &str) {
   let Some(value) = text.parse::<f64>().ok().filter(|value| value.is_finite()) else {
      return;
   };
   STATE.with_borrow_mut(|state| {
      if state.sliding != Some(hook) {
         state.before = Some((state.design.clone(), state.on));
         state.sliding = Some(hook);
      }
      state.on = true;
      state.design.slide(hook, value);
   });
   follow(false);
   draw_soon().await;
}

impl Design {
   fn slide(&mut self, hook: Hook, value: f64) {
      let place = match hook {
         Hook::Blur => &mut self.blur,
         Hook::Dim => &mut self.dim,
         Hook::Color => &mut self.color,
         Hook::Corners => &mut self.corners,
         Hook::Soft => &mut self.soft,
         Hook::Bend => &mut self.bend,
         Hook::Light => &mut self.light,
         Hook::Line => &mut self.line,
         _ => {
            if let Some(area) = hook.area() {
               self.set_solid(area, value);
            }
            return;
         },
      };
      *place = value;
   }
}

async fn type_color(of: Colored, color: u32) {
   let is_known = STATE.with_borrow_mut(|state| {
      if let Some(window) = &mut state.window {
         window.typed(of, color);
      }
      state.design.color_of(of) == color
   });
   if !is_known {
      change(|design| design.set_color(of, color)).await;
   }
}

async fn choose_picture() {
   match looks::pick_picture().await {
      Ok(Some(file)) => {
         change(|design| {
            design.picture = Some(file);
            design.set_behind(Behind::Picture);
         })
         .await;
      },
      Ok(None) => follow(true),
      Err(LookTrouble::Failed(why)) => {
         app::warn(&format!("glass-ui: the picture wasn't used: {why}"));
         screen::toast("This picture couldn't be used. Try a JPG, PNG or WebP file");
         follow(true);
      },
      Err(LookTrouble::OtherSystem) => screen::toast("Glass UI only works on Windows"),
   }
}

async fn use_background(key: &str) {
   let Some(behind) = Behind::from_key(key) else {
      return;
   };
   let (is_worn, has_picture) = STATE.with_borrow(|state| {
      (
         state.design.behind() == behind,
         state.design.picture.is_some(),
      )
   });
   if is_worn {
      return;
   }
   if behind == Behind::Picture && !has_picture {
      choose_picture().await;
      return;
   }
   change(|design| design.set_behind(behind)).await;
}

fn remember_theme(now: DiscordTheme) -> bool {
   let kept = Kept::from(now);
   STATE.with_borrow_mut(|state| {
      if state.kept.as_ref() == Some(&kept) {
         return false;
      }
      store::keep(THEME_KEY, &kept);
      let theme = kept.blend();
      let is_new = state.theme != theme;
      state.theme = theme;
      state.kept = Some(kept);
      is_new && state.on && state.design.behind() == Behind::Discord
   })
}

fn come_back_on_top(preset: &Preset) {
   let old = STATE.with_borrow_mut(|state| {
      let is_worn = state
         .design
         .preset()
         .is_some_and(|worn| worn.name == preset.name);
      is_worn.then(|| std::mem::take(&mut state.worn))
   });
   drop(old);
}

async fn use_look(name: &str) {
   if name == OWN {
      return;
   }
   if let Some(preset) = PRESETS.iter().find(|preset| preset.name == name) {
      come_back_on_top(preset);
      change(|design| design.dress_like(preset)).await;
   }
}

async fn undo() {
   let is_back = STATE.with_borrow_mut(|state| {
      let Some((design, on)) = state.before.take() else {
         return false;
      };
      let now = std::mem::replace(&mut state.design, design);
      state.before = Some((now, state.on));
      state.on = on;
      state.sliding = None;
      true
   });
   if !is_back {
      screen::toast("There's nothing to take back");
      return;
   }
   follow(true);
   draw_soon().await;
}

async fn switch() {
   STATE.with_borrow_mut(|state| {
      state.on = !state.on;
      state.sliding = None;
   });
   follow(false);
   draw_soon().await;
}

fn look_again() -> bool {
   let can = Can {
      bend:         glass::bends(),
      show_desktop: glass::shows_desktop(),
   };
   STATE.with_borrow_mut(|state| std::mem::replace(&mut state.can, can) != can)
}

fn open() {
   look_again();
   let window = STATE.with_borrow(Window::open);
   if window.is_none() {
      screen::toast("Glass UI couldn't be opened. Try again in a moment");
   }
   let old = STATE.with_borrow_mut(|state| std::mem::replace(&mut state.window, window));
   drop(old);
}

struct GlassUi;

#[velacord_sdk::plugin(
   platform: "windows",
   description: "Turns Discord into glass, like on a phone. Your desktop shines through every area, or your wallpaper, your own picture, your Discord theme or colors if you prefer. Pick a look or set everything yourself with the button next to the settings gear or with /glass",
   warning: "Saves your look, a copy of your picture and the colors of your Discord theme on this PC and sends nothing. It gets those colors from Velacord and has no access to your messages or your account. If you use another theme plugin too, the one you changed last is shown",
   version: "1.1.0",
   min_velacord: "2027.01.01.1600",
   author: "Mitzu",
   enabled: false,
   tags: Hook,
)]
impl Plugin for GlassUi {
   async fn start() -> Result<(), String> {
      options::show(&[
         OptionRow::button([
            OPEN,
            "Open Glass UI",
            "Pick a look or set everything yourself",
         ]),
         OptionRow::switch(
            [
               PANEL_BUTTON,
               "Button next to the settings gear",
               "Opens Glass UI. It also opens with /glass",
            ],
            true,
         ),
      ]);
      Slash::new("glass", "Open Glass UI").offer(Hook::Command);
      show_button();
      let saved = store::load::<Design>(DESIGN_KEY).map(Design::mended);
      let is_off = store::load::<bool>(OFF_KEY).unwrap_or(false);
      STATE.with_borrow_mut(|state| {
         state.design = saved.unwrap_or_else(Design::untouched);
         state.on = !is_off;
         state.kept = store::load::<Kept>(THEME_KEY);
         state.theme = state.kept.clone().unwrap_or_else(Kept::unknown).blend();
      });
      if let Some(now) = glass::theme_in_use() {
         remember_theme(now);
      }
      look_again();
      draw();
      app::sleep(FIRST_FRAMES_MS).await;
      if look_again() {
         draw();
      }
      Ok(())
   }

   async fn stop() {
      let old =
         STATE.with_borrow_mut(|state| (state.window.take(), std::mem::take(&mut state.worn)));
      drop(old);
   }

   async fn changed(key: String, _value: options::Value) {
      if key == PANEL_BUTTON {
         show_button();
      }
   }

   async fn pressed(key: String) {
      if key == OPEN {
         open();
      }
   }

   async fn theme(now: DiscordTheme) {
      if remember_theme(now) {
         draw_soon().await;
      }
   }

   async fn run(_tag: Hook, _call: Call) -> commands::Answer {
      open();
      commands::Answer::Nothing
   }

   async fn touched(tag: Hook, touch: Touch, _spot: Spot) {
      match (tag, touch) {
         (Hook::Button, Touch::Pressed) => open(),
         (Hook::Window, Touch::Closed) => {
            let window = STATE.with_borrow_mut(|state| state.window.take());
            drop(window);
         },
         (Hook::Look, Touch::Typed(name)) => use_look(&name).await,
         (Hook::Undo, Touch::Pressed) => undo().await,
         (Hook::Switch, Touch::Pressed) => switch().await,
         (Hook::Behind, Touch::Typed(key)) => use_background(&key).await,
         (Hook::Choose, Touch::Pressed) => choose_picture().await,
         (_, Touch::Typed(text) | Touch::Entered(text)) => {
            if let Some(of) = tag.color() {
               if let Some(color) = parsed(&text) {
                  type_color(of, color).await;
               }
            } else {
               slide(tag, &text).await;
            }
         },
         _ => {},
      }
   }
}
