use crate::{
   Color,
   Icon,
   view::{
      Align,
      Badge,
      Button,
      ButtonLook,
      Card,
      Check,
      Gap,
      Input,
      InputLook,
      Lettering,
      Node,
      Part,
      Picture,
      Scroll,
      Stack,
      Stat,
      Words,
   },
};

impl Button {
   pub fn new(label: impl Into<String>, look: ButtonLook) -> Self {
      Self {
         look,
         icon: None,
         label: label.into(),
         active: false,
         disabled: false,
      }
   }

   #[must_use]
   pub fn with(self, icon: Icon) -> Self {
      Self {
         icon: Some(icon),
         ..self
      }
   }

   #[must_use]
   pub fn drawn(self, svg: impl Into<String>) -> Self {
      self.with(Icon::Drawn(svg.into()))
   }

   #[must_use]
   pub fn named(self, icon: &str) -> Self {
      self.with(Icon::Named(icon.to_owned()))
   }

   #[must_use]
   pub fn lit(self, active: bool) -> Self {
      Self { active, ..self }
   }

   #[must_use]
   pub fn locked(self, disabled: bool) -> Self {
      Self { disabled, ..self }
   }
}

impl Words {
   pub fn new(text: impl Into<String>, lettering: Lettering) -> Self {
      Self {
         text: text.into(),
         color: None,
         lettering,
      }
   }

   #[must_use]
   pub fn tinted(self, color: impl Into<Option<Color>>) -> Self {
      Self {
         color: color.into(),
         ..self
      }
   }
}

impl Stack {
   #[must_use]
   pub const fn new(gap: Gap, align: Align) -> Self {
      Self {
         gap,
         align,
         wraps: false,
      }
   }

   #[must_use]
   pub fn wrapping(self) -> Self {
      Self {
         wraps: true,
         ..self
      }
   }
}

impl From<Button> for Part {
   fn from(button: Button) -> Self {
      Self::Button(button)
   }
}

impl From<Words> for Part {
   fn from(words: Words) -> Self {
      Self::Words(words)
   }
}

fn plain(part: &Part) -> Option<Node> {
   node(0, part)
}

pub fn node(tag: u32, part: &Part) -> Option<Node> {
   Node::new(tag, part).ok()
}

pub fn add(parent: &Node, child: Option<Node>) {
   if let Some(child) = child {
      parent.put(&child, None);
   }
}

pub fn column(tag: u32, gap: Gap) -> Option<Node> {
   node(
      tag,
      &Part::Column(Stack {
         gap,
         align: Align::Stretch,
         wraps: false,
      }),
   )
}

pub fn row(tag: u32, gap: Gap) -> Option<Node> {
   node(
      tag,
      &Part::Row(Stack {
         gap,
         align: Align::Middle,
         wraps: true,
      }),
   )
}

#[must_use]
pub fn scroll() -> Option<Node> {
   grid(1)
}

#[must_use]
pub fn grid(columns: u8) -> Option<Node> {
   plain(&Part::Scroll(Scroll {
      columns,
      tallest: None,
   }))
}

#[must_use]
pub fn line() -> Option<Node> {
   plain(&Part::Line)
}

#[must_use]
pub fn words(text: &str, lettering: Lettering, color: Option<Color>) -> Part {
   Part::Words(Words {
      text: text.to_owned(),
      color,
      lettering,
   })
}

#[must_use]
pub fn text(text: &str, lettering: Lettering) -> Option<Node> {
   plain(&words(text, lettering, None))
}

#[must_use]
pub fn colored(text: &str, lettering: Lettering, color: Color) -> Option<Node> {
   plain(&words(text, lettering, Some(color)))
}

#[must_use]
pub fn face(label: &str, look: ButtonLook, icon: Option<Icon>) -> Part {
   Part::Button(Button {
      look,
      icon,
      label: label.to_owned(),
      active: false,
      disabled: false,
   })
}

pub fn button(tag: u32, label: &str, look: ButtonLook) -> Option<Node> {
   node(tag, &face(label, look, None))
}

pub fn symbol(tag: u32, label: &str, icon: &str) -> Option<Node> {
   let icon = Icon::Named(icon.to_owned());
   node(tag, &face(label, ButtonLook::Symbol, Some(icon)))
}

fn typed(tag: u32, look: InputLook, text: &str, hint: &str, many: bool) -> Option<Node> {
   node(
      tag,
      &Part::Input(Input {
         look,
         hint: hint.to_owned(),
         text: text.to_owned(),
         many_lines: many,
      }),
   )
}

pub fn field(tag: u32, text: &str, hint: &str, many_lines: bool) -> Option<Node> {
   typed(tag, InputLook::Normal, text, hint, many_lines)
}

pub fn search(tag: u32, text: &str, hint: &str) -> Option<Node> {
   typed(tag, InputLook::Search, text, hint, false)
}

pub fn checkbox(tag: u32, label: &str, on: bool) -> Option<Node> {
   node(
      tag,
      &Part::Checkbox(Check {
         on,
         label: label.to_owned(),
      }),
   )
}

fn stacked<'a>(texts: impl IntoIterator<Item = (&'a str, Lettering)>, gap: Gap) -> Option<Node> {
   let stack = column(0, gap)?;
   for (shown, lettering) in texts {
      add(&stack, text(shown, lettering));
   }
   Some(stack)
}

#[must_use]
pub fn card(title: Option<&str>, edge: Option<Color>) -> Option<Node> {
   let card = plain(&Part::Card(Card {
      title: title.map(str::to_owned),
      edge,
   }));
   card.or_else(|| stacked(title.map(|title| (title, Lettering::Title)), Gap::Small))
}

#[must_use]
pub fn stat(label: &str, value: &str, hint: Option<&str>, color: Option<Color>) -> Option<Node> {
   let stat = plain(&Part::Stat(Stat {
      value: value.to_owned(),
      label: label.to_owned(),
      hint: hint.map(str::to_owned),
      color,
   }));
   stat.or_else(|| {
      let hint = hint.map(|hint| (hint, Lettering::Quiet));
      let lines = [(label, Lettering::Label), (value, Lettering::Normal)];
      stacked(lines.into_iter().chain(hint), Gap::Tiny)
   })
}

#[must_use]
pub fn badge(text: &str, color: Color) -> Option<Node> {
   let badge = plain(&Part::Badge(Badge {
      text:  text.to_owned(),
      color: Some(color),
   }));
   badge.or_else(|| colored(text, Lettering::Label, color))
}

#[must_use]
pub fn picture(url: &str, width: u32, height: u32) -> Option<Node> {
   plain(&Part::Picture(Picture {
      url: url.to_owned(),
      width,
      height,
   }))
}

#[must_use]
pub fn fit(width: u32, height: u32, most_wide: u32, most_high: u32) -> (u32, u32) {
   if width == 0 || height == 0 {
      return (most_wide, most_high);
   }
   let shrink = |side: u32, most: u32| f64::from(most) / f64::from(side);
   let scale = shrink(width, most_wide)
      .min(shrink(height, most_high))
      .min(1.0);
   let scaled = |side: u32| (f64::from(side) * scale).round().max(1.0) as u32;
   (scaled(width), scaled(height))
}

#[cfg(test)]
mod tests {
   use super::fit;

   #[test]
   fn pictures_shrink_and_never_grow() {
      assert_eq!(fit(800, 400, 200, 200), (200, 100));
      assert_eq!(fit(50, 40, 200, 200), (50, 40));
      assert_eq!(fit(0, 40, 200, 100), (200, 100));
      assert_eq!(fit(4000, 1, 200, 200), (200, 1));
   }
}
