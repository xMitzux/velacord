use crate::{
   library::NamedGif,
   velacord::plugin::ui::{
      Align,
      Button,
      ButtonStyle,
      Component,
      Image,
      Input,
      InputStyle,
      Node,
      Scroll,
      Space,
      Stack,
      Text,
      TextStyle,
      UiError,
   },
};

pub const PLAIN: u32 = 0;

pub fn column(tag: u32, gap: Space, align: Align) -> Result<Node, UiError> {
   Node::create(tag, &Component::Column(Stack {
      gap,
      align,
      wrap: false,
   }))
}

pub fn row(gap: Space) -> Result<Node, UiError> {
   Node::create(PLAIN, &Component::Row(Stack {
      gap,
      align: Align::Center,
      wrap: false,
   }))
}

pub fn scroll(height: u32) -> Result<Node, UiError> {
   Node::create(PLAIN, &Component::Scroll(Scroll {
      max_height: Some(height),
      columns:    1,
   }))
}

pub fn text(value: &str, style: TextStyle) -> Result<Node, UiError> {
   Node::create(PLAIN, &Component::Text(Text {
      value: value.to_owned(),
      style,
      color: None,
   }))
}

pub fn button(label: &str, style: ButtonStyle, disabled: bool) -> Component {
   Component::Button(Button {
      label: label.to_owned(),
      icon: None,
      style,
      active: false,
      disabled,
   })
}

pub fn field(tag: u32, initial: &str, placeholder: &str, style: InputStyle) -> Result<Node, UiError> {
   Node::create(tag, &Component::Input(Input {
      initial: initial.to_owned(),
      placeholder: placeholder.to_owned(),
      style,
      multiline: false,
   }))
}

fn fitted(width: u32, height: u32, widest: u32, tallest: u32) -> (u32, u32) {
   if width == 0 || height == 0 {
      return (tallest, tallest);
   }
   let (width, height) = (u64::from(width), u64::from(height));
   let by_height = (width * u64::from(tallest) / height, u64::from(tallest));
   let by_width = (u64::from(widest), height * u64::from(widest) / width);
   let (wide, tall) = if by_height.0 <= u64::from(widest) { by_height } else { by_width };
   let pixels = |length: u64| u32::try_from(length).unwrap_or(u32::MAX).max(1);
   (pixels(wide), pixels(tall))
}

pub fn picture(gif: &NamedGif, widest: u32, tallest: u32) -> Result<Option<Node>, UiError> {
   if gif.preview.is_empty() {
      return Ok(None);
   }
   let (width, height) = fitted(gif.width, gif.height, widest, tallest);
   Node::create(PLAIN, &Component::Image(Image {
      url: gif.preview.clone(),
      width,
      height,
   }))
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
