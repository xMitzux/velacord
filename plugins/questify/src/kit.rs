use velacord_sdk::{
   build,
   view::{
      Button,
      ButtonLook,
      Gap,
      Node,
      Part,
   },
};

pub fn row() -> Option<Node> {
   build::row(0, Gap::Medium)
}

pub fn button(tag: u32, label: &str, style: ButtonLook, disabled: bool) -> Option<Node> {
   build::node(tag, &Part::from(Button::new(label, style).locked(disabled)))
}
