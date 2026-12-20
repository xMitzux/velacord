use crate::velacord::plugin::{
   types::Icon,
   ui::{
      Align,
      Button,
      ButtonStyle,
      Component,
      Input,
      InputStyle,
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

pub fn scroll(max_height: u32) -> Option<Node> {
   Node::create(
      0,
      &Component::Scroll(Scroll {
         max_height: Some(max_height),
         columns:    1,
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

pub fn text(value: &str, style: TextStyle, color: Option<u32>) -> Option<Node> {
   Node::create(0, &line(value, style, color)).ok()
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

pub fn ghost(tag: u32, label: &str, icon: Option<Icon>, disabled: bool) -> Option<Node> {
   Node::create(
      tag,
      &Component::Button(Button {
         label: label.to_owned(),
         icon,
         style: ButtonStyle::Ghost,
         active: false,
         disabled,
      }),
   )
   .ok()
}

pub fn add(parent: &Node, child: Option<Node>) {
   if let Some(child) = child {
      parent.insert(&child, None);
   }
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

pub fn labelled(parent: &Node, label: &str, control: &Node) {
   let Some(group) = column(0, Space::Xs) else {
      return;
   };
   add(&group, text(label, TextStyle::Label, None));
   group.insert(control, None);
   parent.insert(&group, None);
}
