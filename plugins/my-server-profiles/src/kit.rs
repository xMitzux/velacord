use crate::velacord::plugin::{
   ui::{
      Align,
      Badge,
      Card,
      Component,
      Image,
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

pub fn count(amount: usize, one: &str, many: &str) -> String {
   if amount == 1 {
      format!("1 {one}")
   } else {
      format!("{amount} {many}")
   }
}
