use velacord_sdk::{
   build,
   view::{
      Align,
      Gap,
      Node,
      Part,
      Stack,
   },
};

pub fn strip(tag: u32, gap: Gap) -> Option<Node> {
   build::node(
      tag,
      &Part::Row(Stack {
         gap,
         align: Align::Middle,
         wraps: false,
      }),
   )
}
