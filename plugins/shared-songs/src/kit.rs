#![allow(dead_code)]

use crate::velacord::plugin::{
   types::Icon,
   ui::{
      Align,
      Badge,
      Button,
      ButtonStyle,
      Card,
      Component,
      Image,
      Input,
      InputStyle,
      Node,
      Scroll,
      Space,
      Stack,
      Stat,
      Text,
      TextStyle,
   },
};

pub fn column(tag: u32, gap: Space) -> Option<Node> {
   Node::create(
      tag,
      &Component::Column(Stack {
         gap,
         align: Align::Stretch,
         wrap: false,
      }),
   )
   .ok()
}

pub fn row(tag: u32, gap: Space) -> Option<Node> {
   Node::create(
      tag,
      &Component::Row(Stack {
         gap,
         align: Align::Center,
         wrap: true,
      }),
   )
   .ok()
}

pub fn line(value: &str, style: TextStyle, color: Option<u32>) -> Component {
   Component::Text(Text {
      value: value.to_owned(),
      style,
      color,
   })
}

pub fn text(value: &str, style: TextStyle) -> Option<Node> {
   Node::create(0, &line(value, style, None)).ok()
}

pub fn tinted(value: &str, style: TextStyle, color: u32) -> Option<Node> {
   Node::create(0, &line(value, style, Some(color))).ok()
}

pub fn look(label: &str, style: ButtonStyle, icon: Option<Icon>) -> Component {
   Component::Button(Button {
      label: label.to_owned(),
      icon,
      style,
      active: false,
      disabled: false,
   })
}

pub fn button(tag: u32, label: &str, style: ButtonStyle) -> Option<Node> {
   Node::create(tag, &look(label, style, None)).ok()
}

pub fn search(tag: u32, initial: &str, placeholder: &str) -> Option<Node> {
   Node::create(
      tag,
      &Component::Input(Input {
         initial: initial.to_owned(),
         placeholder: placeholder.to_owned(),
         style: InputStyle::Search,
         multiline: false,
      }),
   )
   .ok()
}

pub fn scroll() -> Option<Node> {
   Node::create(
      0,
      &Component::Scroll(Scroll {
         max_height: None,
         columns:    1,
      }),
   )
   .ok()
}

pub fn divider() -> Option<Node> {
   Node::create(0, &Component::Divider).ok()
}

pub fn badge(value: &str, color: u32) -> Option<Node> {
   Node::create_badge(0, &Badge {
      text:  value.to_owned(),
      color: Some(color),
   })
   .ok()
   .or_else(|| tinted(value, TextStyle::Label, color))
}

pub fn card(title: Option<&str>, accent: Option<u32>) -> Option<Node> {
   Node::create_card(0, &Card {
      title:  title.map(str::to_owned),
      accent,
   })
   .ok()
   .or_else(|| {
      let fallback = column(0, Space::Sm)?;
      if let Some(title) = title {
         add(&fallback, text(title, TextStyle::Heading));
      }
      Some(fallback)
   })
}

pub fn stat(label: &str, value: &str, hint: Option<&str>, accent: Option<u32>) -> Option<Node> {
   Node::create_stat(0, &Stat {
      label: label.to_owned(),
      value: value.to_owned(),
      hint: hint.map(str::to_owned),
      accent,
   })
   .ok()
   .or_else(|| {
      let fallback = column(0, Space::Xs)?;
      add(&fallback, text(label, TextStyle::Label));
      add(&fallback, text(value, TextStyle::Body));
      if let Some(hint) = hint {
         add(&fallback, text(hint, TextStyle::Muted));
      }
      Some(fallback)
   })
}

pub fn add(parent: &Node, child: Option<Node>) {
   if let Some(child) = child {
      parent.insert(&child, None);
   }
}

pub fn grid(columns: u8) -> Option<Node> {
   Node::create(
      0,
      &Component::Scroll(Scroll {
         max_height: None,
         columns,
      }),
   )
   .ok()
}

pub fn image(url: &str, width: u32, height: u32) -> Option<Node> {
   Node::create(
      0,
      &Component::Image(Image {
         url: url.to_owned(),
         width,
         height,
      }),
   )
   .ok()
}

pub fn icon_button(tag: u32, label: &str, icon: &str) -> Option<Node> {
   Node::create(tag, &look(label, ButtonStyle::Icon, Some(Icon::Mana(icon.to_owned())))).ok()
}

pub fn field(tag: u32, initial: &str, placeholder: &str, multiline: bool) -> Option<Node> {
   Node::create(
      tag,
      &Component::Input(Input {
         initial: initial.to_owned(),
         placeholder: placeholder.to_owned(),
         style: InputStyle::Plain,
         multiline,
      }),
   )
   .ok()
}

pub fn fit(width: u32, height: u32, most_wide: u32, most_high: u32) -> (u32, u32) {
   if width == 0 || height == 0 {
      return (most_wide, most_high);
   }
   let by_width = f64::from(most_wide) / f64::from(width);
   let by_height = f64::from(most_high) / f64::from(height);
   let scale = by_width.min(by_height).min(1.0);
   let scaled = |side: u32| {
      let value = (f64::from(side) * scale).round();
      if value < 1.0 { 1 } else { value as u32 }
   };
   (scaled(width), scaled(height))
}

pub fn size(bytes: u64) -> String {
   const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
   if bytes < 1024 {
      return format!("{bytes} B");
   }
   let mut value = bytes as f64 / 1024.0;
   let mut unit = 0;
   while value >= 1024.0 && unit < UNITS.len() - 1 {
      value /= 1024.0;
      unit += 1;
   }
   if value >= 100.0 {
      format!("{value:.0} {}", UNITS[unit])
   } else {
      format!("{value:.1} {}", UNITS[unit])
   }
}

pub fn count(amount: usize, one: &str, many: &str) -> String {
   if amount == 1 {
      format!("1 {one}")
   } else {
      format!("{amount} {many}")
   }
}

pub fn clip(text: &str, most: usize) -> String {
   let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.chars().count() <= most {
      return flat;
   }
   format!("{}…", flat.chars().take(most).collect::<String>().trim_end())
}
