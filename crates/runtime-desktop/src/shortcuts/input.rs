#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Window {
   Wayland(usize),
   X11(u32),
}

#[derive(Debug, Default)]
pub struct Focus(Option<Option<Window>>);

impl Focus {
   #[cfg(target_os = "linux")]
   pub const fn new() -> Self {
      Self(None)
   }

   pub const fn moved(&mut self, window: Option<Window>) {
      self.0 = Some(window);
   }

   pub fn is_in_discord(&self) -> Option<bool> {
      self.0.map(|window| window.is_some())
   }

   pub fn x11(&mut self, event: &X11<'_>) {
      let Some((kind, window)) = event.focus() else {
         return;
      };
      let window = Some(Window::X11(window));
      if kind == X11::FOCUS {
         self.moved(window);
      } else if self.0 == Some(window) {
         self.moved(None);
      }
   }
}

pub struct X11<'a>(pub &'a [u8]);

impl X11<'_> {
   const FOCUS: u8 = 9;
   const BLUR: u8 = 10;
   const EXTENSION: u8 = 35;

   fn bytes<const MANY: usize>(&self, at: usize) -> Option<[u8; MANY]> {
      self.0.get(at..)?.first_chunk().copied()
   }

   pub fn kind(&self) -> u8 {
      self.0.first().map_or(0, |kind| kind & 0x7F)
   }

   pub fn key(&self) -> Option<(u32, u32)> {
      const FIRST_KEY: u32 = 8;

      let [key] = self.bytes(1)?;
      let down = u16::from_ne_bytes(self.bytes(28)?);
      Some((u32::from(key).wrapping_sub(FIRST_KEY), u32::from(down)))
   }

   fn focus(&self) -> Option<(u8, u32)> {
      const BY_THE_MOUSE: u8 = 5;

      let (kind, reason, window) = match self.kind() {
         Self::EXTENSION => (u16::from_ne_bytes(self.bytes(8)?), 19, 24),
         kind => (u16::from(kind), 1, 4),
      };
      let kind = u8::try_from(kind).ok()?;
      let is_focus = matches!(kind, Self::FOCUS | Self::BLUR);
      let is_meant = is_focus && self.bytes(reason)? != [BY_THE_MOUSE];
      Some((kind, u32::from_ne_bytes(self.bytes(window)?))).filter(|_| is_meant)
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn event(kind: u8, detail: u8, parts: &[(usize, &[u8])]) -> Vec<u8> {
      let mut event = vec![0; 32];
      event[0] = kind;
      event[1] = detail;
      for &(at, bytes) in parts {
         event[at..at + bytes.len()].copy_from_slice(bytes);
      }
      event
   }

   fn focus(kind: u8, reason: u8, window: u32) -> Vec<u8> {
      event(kind, reason, &[(4, &window.to_ne_bytes())])
   }

   fn by_extension(kind: u16, reason: u8, window: u32) -> Vec<u8> {
      event(X11::EXTENSION, 0, &[
         (8, &kind.to_ne_bytes()),
         (19, &[reason]),
         (24, &window.to_ne_bytes()),
      ])
   }

   #[test]
   fn the_keyboard_focus_is_followed_on_x11() {
      let mut seen = Focus::default();
      let mut after = |event: &[u8]| {
         seen.x11(&X11(event));
         seen.is_in_discord()
      };
      assert_eq!(after(&focus(X11::FOCUS, 5, 7)), None);
      assert_eq!(after(&focus(X11::FOCUS, 0, 7)), Some(true));
      assert_eq!(after(&focus(X11::BLUR, 5, 7)), Some(true));
      assert_eq!(after(&focus(X11::BLUR, 0, 8)), Some(true));
      assert_eq!(after(&focus(X11::BLUR, 0, 7)), Some(false));
      assert_eq!(after(&by_extension(9, 5, 7)), Some(false));
      assert_eq!(after(&by_extension(9, 0, 7)), Some(true));
      assert_eq!(after(&by_extension(10, 0, 7)), Some(false));
   }

   #[test]
   fn what_is_too_short_or_unknown_is_left_out() {
      let mut seen = Focus::default();
      seen.x11(&X11(&[]));
      seen.x11(&X11(&focus(X11::FOCUS, 0, 7)[..6]));
      seen.x11(&X11(&by_extension(9, 0, 7)[..26]));
      seen.x11(&X11(&by_extension(265, 0, 7)));
      seen.x11(&X11(&event(12, 0, &[])));
      assert_eq!(seen.is_in_discord(), None);
   }

   #[test]
   fn wayland_says_which_window_has_the_focus() {
      let mut seen = Focus::default();
      seen.moved(Some(Window::Wayland(9)));
      assert_eq!(seen.is_in_discord(), Some(true));
      seen.moved(None);
      assert_eq!(seen.is_in_discord(), Some(false));
   }

   #[test]
   fn a_key_comes_with_its_modifiers() {
      let pressed = event(2, 38, &[(28, &5_u16.to_ne_bytes())]);
      assert_eq!(X11(&pressed).key(), Some((30, 5)));
      assert_eq!(X11(&[2 | 0x80]).kind(), 2);
   }
}
