use phoenix_runtime::IconChoice;

use crate::gpui::{
   self,
   RawDiv,
   argb_to_hsla,
   gpui_px,
};

const TILE: u32 = 0xFF1C_1936;
const EDGE: u32 = 0xFF7C_5CF6;
const MARK: u32 = 0xFFB7_9CFF;
const STAR: u32 = 0xFFF6_C453;
const POSITION_RELATIVE: u8 = 0;
const POSITION_ABSOLUTE: u8 = 1;

const V_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\"><path \
                     d=\"M30 41 L50 77 L70 41\" fill=\"none\" stroke=\"#fff\" stroke-width=\"13\" \
                     stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg>";
const STAR_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\"><path \
                        d=\"M50 13Q50 26 63 26Q50 26 50 39Q50 26 37 26Q50 26 50 13Z\" \
                        fill=\"#fff\"/></svg>";

fn layer(svg: &str, size: f32, argb: u32) -> Option<RawDiv> {
   let path = crate::icons::path(&IconChoice::Svg(svg.to_owned()))?;
   let mut shape = gpui::svg_any(path, gpui_px(size), argb_to_hsla(argb))?;
   let mut holder = gpui::raw_div()?;
   gpui::style_div(&mut holder, |s| {
      s.set(s.at.position, POSITION_ABSOLUTE);
      s.length(s.at.inset[0], gpui_px(0.0));
      s.length(s.at.inset[3], gpui_px(0.0));
      s.length(s.at.size[0], gpui_px(size));
      s.length(s.at.size[1], gpui_px(size));
   });
   gpui::push_any(&mut holder, &mut shape).then_some(holder)
}

pub fn mark(size: f32) -> Option<RawDiv> {
   let border = (size / 32.0).max(1.0);
   let inner = size - border * 2.0;
   let mut tile = gpui::raw_div()?;
   gpui::style_div(&mut tile, |s| {
      s.set(s.at.position, POSITION_RELATIVE);
      s.length(s.at.size[0], gpui_px(size));
      s.length(s.at.size[1], gpui_px(size));
      s.length(s.at.min_size[0], gpui_px(size));
      s.lengths(&s.at.border.corners, gpui_px(size * 0.24));
      s.lengths(&s.at.border.widths, gpui_px(border));
      s.hsla(s.at.border.color, argb_to_hsla(EDGE));
      s.solid_background(argb_to_hsla(TILE));
   });
   tile = gpui::push_div(tile, layer(V_SVG, inner, MARK)?);
   Some(gpui::push_div(tile, layer(STAR_SVG, inner, STAR)?))
}
