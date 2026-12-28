use crate::gpui::{
   self,
   RawAnyElement,
   RawDiv,
   Style,
};

pub const TOP: usize = 0;
pub const RIGHT: usize = 1;
pub const BOTTOM: usize = 2;
pub const LEFT: usize = 3;
pub const WIDE: usize = 0;
pub const TALL: usize = 1;

pub const ABSOLUTE: u8 = 1;
pub const ALIGN_START: u8 = 2;
pub const ALIGN_CENTER: u8 = 4;
pub const POINTING_HAND: u8 = 5;

pub fn styled(mut div: RawDiv, style: impl FnOnce(&Style)) -> RawDiv {
   gpui::style_div(&mut div, style);
   div
}

pub fn holding(div: RawDiv, children: impl IntoIterator<Item = RawDiv>) -> RawDiv {
   children.into_iter().fold(div, gpui::push_div)
}

pub fn around(mut div: RawDiv, mut element: RawAnyElement) -> Option<RawDiv> {
   gpui::push_any(&mut div, &mut element).then_some(div)
}
