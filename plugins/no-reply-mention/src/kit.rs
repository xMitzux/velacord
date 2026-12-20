use crate::velacord::plugin::ui::{
   Align,
   Button,
   ButtonStyle,
   Checkbox,
   Component,
   Input,
   InputStyle,
   Node,
   Scroll,
   Space,
   Stack,
   Text,
   TextStyle,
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

pub fn row(gap: Space) -> Option<Node> {
   Node::create(
      0,
      &Component::Row(Stack {
         gap,
         align: Align::Center,
         wrap: false,
      }),
   )
   .ok()
}

pub fn scroll(height: u32) -> Option<Node> {
   Node::create(
      0,
      &Component::Scroll(Scroll {
         max_height: Some(height),
         columns:    1,
      }),
   )
   .ok()
}

pub fn text(value: &str, style: TextStyle, color: Option<u32>) -> Option<Node> {
   Node::create(
      0,
      &Component::Text(Text {
         value: value.to_owned(),
         style,
         color,
      }),
   )
   .ok()
}

pub fn button(tag: u32, label: &str, style: ButtonStyle) -> Option<Node> {
   Node::create(
      tag,
      &Component::Button(Button {
         label: label.to_owned(),
         icon: None,
         style,
         active: false,
         disabled: false,
      }),
   )
   .ok()
}

pub fn checkbox(tag: u32, label: &str, checked: bool) -> Option<Node> {
   Node::create_checkbox(tag, &Checkbox {
      label: label.to_owned(),
      checked,
   })
   .ok()
}

pub fn search(tag: u32, placeholder: &str) -> Option<Node> {
   Node::create(
      tag,
      &Component::Input(Input {
         initial:     String::new(),
         placeholder: placeholder.to_owned(),
         style:       InputStyle::Search,
         multiline:   false,
      }),
   )
   .ok()
}

pub fn add(parent: &Node, child: Option<Node>) {
   if let Some(child) = child {
      parent.insert(&child, None);
   }
}
