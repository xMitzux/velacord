use phoenix_runtime::IconChoice;

use crate::gpui::{
   self,
   BareBox,
   Style,
   argb_as_hsla,
   gpui_px,
};

const TILE: u32 = 0xFF1C_1936;
const EDGE: u32 = 0xFF7C_5CF6;
const MARK: u32 = 0xFFB7_9CFF;
const STAR: u32 = 0xFFF6_C453;
const POSITION_RELATIVE: u8 = 0;

const V_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\"><path \
                     d=\"M30 41 L50 77 L70 41\" fill=\"none\" stroke=\"#fff\" stroke-width=\"13\" \
                     stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg>";
const STAR_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\"><path \
                        d=\"M50 13Q50 26 63 26Q50 26 50 39Q50 26 37 26Q50 26 50 13Z\" \
                        fill=\"#fff\"/></svg>";

fn layer(svg: &str, size: f32, argb: u32) -> Option<BareBox> {
   let path = crate::icons::path(&IconChoice::Svg(svg.to_owned()))?;
   let picture = gpui::svg_as_any(path, gpui_px(size), argb_as_hsla(argb))?;
   let place = |s: &Style| {
      s.place_at(gpui_px(0.0), gpui_px(0.0));
      s.square(size);
   };
   gpui::bare_box()?.styled(place).holding(picture)
}

pub fn mark(size: f32) -> Option<BareBox> {
   let border = (size / 32.0).max(1.0);
   let tile = gpui::bare_box()?.styled(|s| {
      s.set(s.at.position, POSITION_RELATIVE);
      s.square(size);
      s.length(s.at.min_size[0], gpui_px(size));
      s.round(size * 0.24);
      s.outline(argb_as_hsla(EDGE));
      s.lengths(&s.at.border.widths, gpui_px(border));
      s.plain_ground(argb_as_hsla(TILE));
   });
   let layers = [(V_SVG, MARK), (STAR_SVG, STAR)];
   layers.into_iter().try_fold(tile, |tile, (svg, color)| {
      Some(tile.with(layer(svg, size - border * 2.0, color)?))
   })
}
