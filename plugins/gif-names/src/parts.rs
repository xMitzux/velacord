use velacord_sdk::{
   Trouble,
   view::{
      Align,
      Button,
      ButtonLook,
      Gap,
      Input,
      InputLook,
      Lettering,
      Node,
      Part,
      Picture,
      Scroll,
      Stack,
      Words,
   },
};

use crate::library::NamedGif;

pub const PLAIN: u32 = 0;

pub fn column(tag: u32, gap: Gap, align: Align) -> Result<Node, Trouble> {
   Node::new(
      tag,
      &Part::Column(Stack {
         gap,
         align,
         wraps: false,
      }),
   )
}

pub fn row(gap: Gap) -> Result<Node, Trouble> {
   Node::new(
      PLAIN,
      &Part::Row(Stack {
         gap,
         align: Align::Middle,
         wraps: false,
      }),
   )
}

pub fn scroll(height: u32) -> Result<Node, Trouble> {
   Node::new(
      PLAIN,
      &Part::Scroll(Scroll {
         tallest: Some(height),
         columns: 1,
      }),
   )
}

pub fn text(value: &str, style: Lettering) -> Result<Node, Trouble> {
   Node::new(
      PLAIN,
      &Part::Words(Words {
         text:      value.to_owned(),
         lettering: style,
         color:     None,
      }),
   )
}

pub fn button(label: &str, style: ButtonLook, disabled: bool) -> Part {
   Part::Button(Button {
      label: label.to_owned(),
      icon: None,
      look: style,
      active: false,
      disabled,
   })
}

pub fn field(
   tag: u32,
   initial: &str,
   placeholder: &str,
   style: InputLook,
) -> Result<Node, Trouble> {
   Node::new(
      tag,
      &Part::Input(Input {
         text:       initial.to_owned(),
         hint:       placeholder.to_owned(),
         look:       style,
         many_lines: false,
      }),
   )
}

fn fitted(width: u32, height: u32, widest: u32, tallest: u32) -> (u32, u32) {
   if width == 0 || height == 0 {
      return (tallest, tallest);
   }
   let (width, height) = (u64::from(width), u64::from(height));
   let by_height = (width * u64::from(tallest) / height, u64::from(tallest));
   let by_width = (u64::from(widest), height * u64::from(widest) / width);
   let (wide, tall) = if by_height.0 <= u64::from(widest) {
      by_height
   } else {
      by_width
   };
   let pixels = |length: u64| u32::try_from(length).unwrap_or(u32::MAX).max(1);
   (pixels(wide), pixels(tall))
}

pub fn picture(gif: &NamedGif, widest: u32, tallest: u32) -> Result<Option<Node>, Trouble> {
   if gif.preview.is_empty() {
      return Ok(None);
   }
   let (width, height) = fitted(gif.width, gif.height, widest, tallest);
   Node::new(
      PLAIN,
      &Part::Picture(Picture {
         url: gif.preview.clone(),
         width,
         height,
      }),
   )
   .map(Some)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn pictures_keep_their_shape() {
      assert_eq!(fitted(400, 200, 100, 100), (100, 50));
      assert_eq!(fitted(200, 400, 100, 100), (50, 100));
      assert_eq!(fitted(0, 0, 200, 100), (100, 100));
   }
}
