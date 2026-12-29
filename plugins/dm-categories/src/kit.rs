use velacord_sdk::{
   Icon,
   build,
   view::{
      Button,
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Part,
      Scroll,
   },
};

pub fn scroll(max_height: u32) -> Option<Node> {
   build::node(
      0,
      &Part::Scroll(Scroll {
         tallest: Some(max_height),
         columns: 1,
      }),
   )
}

pub fn text(value: &str, style: Lettering, color: Option<u32>) -> Option<Node> {
   build::node(0, &build::words(value, style, color))
}

pub fn ghost(tag: u32, label: &str, icon: Option<Icon>, disabled: bool) -> Option<Node> {
   build::node(
      tag,
      &Part::Button(Button {
         label: label.to_owned(),
         icon,
         look: ButtonLook::Bare,
         active: false,
         disabled,
      }),
   )
}

pub fn labelled(parent: &Node, label: &str, control: &Node) {
   let Some(group) = build::column(0, Gap::Tiny) else {
      return;
   };
   build::add(&group, text(label, Lettering::Label, None));
   group.put(control, None);
   parent.put(&group, None);
}
