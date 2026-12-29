use velacord_sdk::{
   build,
   view::{
      Align,
      Gap,
      Lettering,
      Node,
      Part,
      Scroll,
      Stack,
   },
};

pub fn row(gap: Gap) -> Option<Node> {
   build::node(
      0,
      &Part::Row(Stack {
         gap,
         align: Align::Middle,
         wraps: false,
      }),
   )
}

pub fn scroll(height: u32) -> Option<Node> {
   build::node(
      0,
      &Part::Scroll(Scroll {
         tallest: Some(height),
         columns: 1,
      }),
   )
}

pub fn text(value: &str, style: Lettering, color: Option<u32>) -> Option<Node> {
   build::node(0, &build::words(value, style, color))
}

pub fn search(tag: u32, placeholder: &str) -> Option<Node> {
   build::search(tag, "", placeholder)
}
