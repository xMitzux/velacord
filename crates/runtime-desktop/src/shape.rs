use crate::gpui::{
   self,
   BareBox,
   RawElement,
   Style,
};

pub const TOP: usize = 0;
pub const RIGHT: usize = 1;
pub const BOTTOM: usize = 2;
pub const LEFT: usize = 3;
pub const WIDE: usize = 0;
pub const TALL: usize = 1;

pub const ABSOLUTE: u8 = 1;
pub const STARTING_ITEMS: u8 = 2;
pub const CENTERED_ITEMS: u8 = 4;
pub const POINTING_HAND: u8 = 5;

pub fn styled(mut div: BareBox, style: impl FnOnce(&Style)) -> BareBox {
   gpui::dress_box(&mut div, style);
   div
}

pub fn holding(div: BareBox, children: impl IntoIterator<Item = BareBox>) -> BareBox {
   children.into_iter().fold(div, gpui::append_box)
}

pub fn around(mut div: BareBox, mut element: RawElement) -> Option<BareBox> {
   gpui::append_any(&mut div, &mut element).then_some(div)
}
