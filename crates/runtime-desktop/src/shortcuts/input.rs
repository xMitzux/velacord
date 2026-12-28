#[cfg(target_os = "linux")]
use std::sync::{
   Mutex,
   MutexGuard,
};

#[cfg(target_os = "linux")] use crate::switches::locked;

const REMEMBERED: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Window {
   Wayland(usize),
   X11(u32),
}

impl Window {
   fn named(name: &str) -> Option<Self> {
      match name.split_once(':')? {
         ("wayland", surface) => surface.parse().ok().map(Self::Wayland),
         ("x11", id) => id.parse().ok().map(Self::X11),
         _ => None,
      }
   }
}

#[derive(Debug)]
struct Recent<K, V>(Vec<(K, V)>);

impl<K: PartialEq, V: Copy> Recent<K, V> {
   fn put(&mut self, key: K, value: V) {
      self.0.retain(|(known, _)| *known != key);
      if self.0.len() == REMEMBERED {
         self.0.remove(0);
      }
      self.0.push((key, value));
   }

   fn get(&self, key: &K) -> Option<V> {
      let mut known = self.0.iter();
      known
         .find(|(known, _)| known == key)
         .map(|&(_, value)| value)
   }
}

#[derive(Debug)]
pub struct Input {
   under:  Option<Window>,
   down:   bool,
   mouse:  Recent<Window, [f32; 2]>,
   focus:  Option<Option<Window>>,
   zoom:   u16,
   scales: Recent<usize, i16>,
}

#[cfg(target_os = "linux")]
static INPUT: Mutex<Input> = Mutex::new(Input::new());

#[cfg(target_os = "linux")]
pub fn input() -> MutexGuard<'static, Input> {
   locked(&INPUT)
}

impl Input {
   const ZOOM_UNIT: f32 = 120.0;

   const fn new() -> Self {
      Self {
         under:  None,
         down:   false,
         mouse:  Recent(Vec::new()),
         focus:  None,
         zoom:   0,
         scales: Recent(Vec::new()),
      }
   }

   pub fn over(&mut self, window: Window, place: [f32; 2]) {
      self.under = Some(window);
      self.mouse.put(window, place);
   }

   pub fn moved(&mut self, place: [f32; 2]) {
      if let Some(window) = self.under {
         self.mouse.put(window, place);
      }
   }

   pub const fn left(&mut self) {
      self.under = None;
      self.down = false;
   }

   pub const fn button(&mut self, down: bool) {
      self.down = down;
   }

   pub const fn focused(&mut self, window: Option<Window>) {
      self.focus = Some(window);
   }

   pub const fn zoomed(&mut self, zoom: u16) {
      self.zoom = zoom;
   }

   pub fn scaled(&mut self, surface: usize, scale: i16) {
      self.scales.put(surface, scale);
   }

   pub fn is_any_focused(&self) -> Option<bool> {
      self.focus.map(|focus| focus.is_some())
   }

   fn scale(&self, window: Window) -> f32 {
      match window {
         Window::X11(_) => 1.0,
         Window::Wayland(_) if self.zoom > 0 => f32::from(self.zoom) / Self::ZOOM_UNIT,
         Window::Wayland(surface) => self.scales.get(&surface).map_or(1.0, f32::from),
      }
   }

   pub fn describe(&self, name: &str) -> Option<String> {
      let window = Window::named(name)?;
      let scale = self.scale(window);
      let mouse = self.mouse.get(&window).map_or_else(
         || "none".to_owned(),
         |[x, y]| format!("{},{}", x * scale, y * scale),
      );
      let down = u8::from(self.down && self.under == Some(window));
      let focused = u8::from(self.focus.is_none_or(|focus| focus == Some(window)));
      Some(format!("{mouse},{down},{focused},{scale}"))
   }

   pub fn x11(&mut self, event: &X11<'_>) {
      const LEFT_BUTTON: u32 = 1;
      const BY_THE_MOUSE: u32 = 5;

      let Some(Seen {
         kind,
         window,
         detail,
         place,
      }) = event.seen()
      else {
         return;
      };
      let window = Window::X11(window);
      match kind {
         X11::PRESS..=X11::ENTER => {
            self.over(window, place);
            if detail == LEFT_BUTTON && matches!(kind, X11::PRESS | X11::RELEASE) {
               self.down = kind == X11::PRESS;
            }
         },
         X11::LEAVE if self.under == Some(window) => self.left(),
         _ if detail == BY_THE_MOUSE => {},
         X11::FOCUS => self.focused(Some(window)),
         X11::BLUR if self.focus == Some(Some(window)) => self.focused(None),
         _ => {},
      }
   }
}

pub struct X11<'a>(pub &'a [u8]);

struct Seen {
   kind:   u8,
   window: u32,
   detail: u32,
   place:  [f32; 2],
}

impl X11<'_> {
   const PRESS: u8 = 4;
   const RELEASE: u8 = 5;
   const ENTER: u8 = 7;
   const LEAVE: u8 = 8;
   const FOCUS: u8 = 9;
   const BLUR: u8 = 10;
   const EXTENSION: u8 = 35;

   fn short(&self, at: usize) -> Option<u16> {
      let bytes = self.0.get(at..)?.first_chunk()?;
      Some(u16::from_ne_bytes(*bytes))
   }

   fn long(&self, at: usize) -> Option<u32> {
      let bytes = self.0.get(at..)?.first_chunk()?;
      Some(u32::from_ne_bytes(*bytes))
   }

   pub fn kind(&self) -> u8 {
      self.0.first().map_or(0, |kind| kind & 0x7F)
   }

   pub fn key(&self) -> Option<(u32, u32)> {
      const FIRST_KEY: u32 = 8;

      let key = u32::from(*self.0.get(1)?).wrapping_sub(FIRST_KEY);
      Some((key, u32::from(self.short(28)?)))
   }

   fn seen(&self) -> Option<Seen> {
      let small = |at| Some(u32::from(*self.0.get(at)?));
      let pixels = |at| Some(f32::from(self.short(at)?.cast_signed()));
      let kind = self.kind();
      match kind {
         Self::PRESS..=Self::LEAVE => {
            Some(Seen {
               kind,
               window: self.long(12)?,
               detail: small(1)?,
               place: [pixels(24)?, pixels(26)?],
            })
         },
         Self::FOCUS | Self::BLUR => {
            Some(Seen {
               kind,
               window: self.long(4)?,
               detail: small(1)?,
               place: [0.0; 2],
            })
         },
         Self::EXTENSION => self.seen_by_extension(),
         _ => None,
      }
   }

   fn seen_by_extension(&self) -> Option<Seen> {
      let kind = u8::try_from(self.short(8)?).ok()?;
      let whole = |at: usize| Some(f32::from(self.short(at + 2)?.cast_signed()));
      let detail = match kind {
         Self::PRESS..=Self::LEAVE => self.long(16)?,
         Self::FOCUS | Self::BLUR => u32::from(*self.0.get(19)?),
         _ => return None,
      };
      Some(Seen {
         kind,
         window: self.long(24)?,
         detail,
         place: [whole(44)?, whole(48)?],
      })
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const WINDOW: Window = Window::X11(7);

   fn event(kind: u8, detail: u8, parts: &[(usize, &[u8])]) -> Vec<u8> {
      let mut event = vec![0; 32];
      event[0] = kind;
      event[1] = detail;
      for &(at, bytes) in parts {
         event[at..at + bytes.len()].copy_from_slice(bytes);
      }
      event
   }

   fn mouse(kind: u8, button: u8, x: i16, y: i16) -> Vec<u8> {
      let (x, y) = (x.to_ne_bytes(), y.to_ne_bytes());
      event(kind, button, &[
         (12, &7_u32.to_ne_bytes()),
         (24, &x),
         (26, &y),
      ])
   }

   fn focus(kind: u8, detail: u8) -> Vec<u8> {
      event(kind, detail, &[(4, &7_u32.to_ne_bytes())])
   }

   fn by_extension(kind: u16, detail: u32, x: i32, y: i32) -> Vec<u8> {
      let mut event = vec![0; 52];
      event[0] = X11::EXTENSION;
      event[8..10].copy_from_slice(&kind.to_ne_bytes());
      let (x, y) = ((x << 16).to_ne_bytes(), (y << 16).to_ne_bytes());
      let parts = [
         (16, detail.to_ne_bytes()),
         (24, 7_u32.to_ne_bytes()),
         (44, x),
         (48, y),
      ];
      for (at, bytes) in parts {
         event[at..at + 4].copy_from_slice(&bytes);
      }
      event
   }

   #[test]
   fn the_mouse_is_followed_on_x11() {
      let mut input = Input::new();
      let says = |input: &Input| input.describe("x11:7").unwrap();
      assert_eq!(says(&input), "none,0,1,1");
      input.x11(&X11(&mouse(6, 0, 10, -4)));
      assert_eq!(says(&input), "10,-4,0,1,1");
      input.x11(&X11(&mouse(X11::PRESS, 3, 11, 5)));
      assert_eq!(says(&input), "11,5,0,1,1");
      input.x11(&X11(&mouse(X11::PRESS, 1, 11, 5)));
      assert_eq!(says(&input), "11,5,1,1,1");
      input.x11(&X11(&mouse(X11::RELEASE, 1, 12, 5)));
      assert_eq!(says(&input), "12,5,0,1,1");
      input.x11(&X11(&by_extension(4, 1, 300, -2)));
      assert_eq!(says(&input), "300,-2,1,1,1");
      input.x11(&X11(&mouse(X11::LEAVE, 0, 0, 0)));
      assert_eq!(says(&input), "300,-2,0,1,1");
      assert_eq!(input.describe("x11:8").unwrap(), "none,0,1,1");
   }

   #[test]
   fn the_keyboard_focus_is_followed_on_x11() {
      let mut input = Input::new();
      assert_eq!(input.is_any_focused(), None);
      input.x11(&X11(&focus(X11::FOCUS, 5)));
      assert_eq!(input.is_any_focused(), None);
      input.x11(&X11(&focus(X11::FOCUS, 0)));
      assert_eq!(input.focus, Some(Some(WINDOW)));
      assert_eq!(input.describe("x11:8").unwrap(), "none,0,0,1");
      input.x11(&X11(&focus(X11::BLUR, 5)));
      assert_eq!(input.is_any_focused(), Some(true));
      input.x11(&X11(&focus(X11::BLUR, 0)));
      assert_eq!(input.is_any_focused(), Some(false));
   }

   #[test]
   fn what_is_too_short_or_unknown_is_left_out() {
      let mut input = Input::new();
      input.x11(&X11(&[]));
      input.x11(&X11(&mouse(6, 0, 1, 1)[..20]));
      input.x11(&X11(&by_extension(4, 1, 1, 1)[..40]));
      input.x11(&X11(&by_extension(30, 1, 1, 1)));
      input.x11(&X11(&event(12, 0, &[])));
      assert_eq!(input.describe("x11:7").unwrap(), "none,0,1,1");
   }

   #[test]
   fn a_key_comes_with_its_modifiers() {
      let pressed = event(2, 38, &[(28, &5_u16.to_ne_bytes())]);
      assert_eq!(X11(&pressed).key(), Some((30, 5)));
      assert_eq!(X11(&[2 | 0x80]).kind(), 2);
   }

   #[test]
   fn wayland_places_grow_with_the_screen() {
      let mut input = Input::new();
      let says = |input: &Input| input.describe("wayland:9").unwrap();
      input.over(Window::Wayland(9), [10.0, 4.5]);
      input.focused(Some(Window::Wayland(9)));
      assert_eq!(says(&input), "10,4.5,0,1,1");
      input.scaled(9, 2);
      input.button(true);
      assert_eq!(says(&input), "20,9,1,1,2");
      input.zoomed(180);
      input.moved([20.0, 2.0]);
      assert_eq!(says(&input), "30,3,1,1,1.5");
      input.left();
      input.moved([0.0, 0.0]);
      assert_eq!(says(&input), "30,3,0,1,1.5");
      for name in ["wayland", "wayland:x", "x11:-1", "other:9", ""] {
         assert_eq!(input.describe(name), None, "{name}");
      }
   }

   #[test]
   fn only_the_last_windows_are_remembered() {
      let mut recent = Recent(Vec::new());
      for key in 0..=REMEMBERED {
         recent.put(key, key * 2);
      }
      recent.put(3, 1);
      assert_eq!((recent.get(&0), recent.get(&3)), (None, Some(1)));
      assert_eq!(recent.get(&REMEMBERED), Some(REMEMBERED * 2));
      assert_eq!(recent.0.len(), REMEMBERED);
   }
}
