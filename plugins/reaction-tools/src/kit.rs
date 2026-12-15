use crate::velacord::plugin::{
   ui::{
      Align,
      Component,
      Image,
      Node,
      Scroll,
      Space,
      Stack,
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
