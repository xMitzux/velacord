const SAMPLES: u32 = 4;
const TILE_TOP: [f32; 3] = [28.0, 25.0, 54.0];
const TILE_BOTTOM: [f32; 3] = [13.0, 15.0, 31.0];
const EDGE: [f32; 3] = [124.0, 92.0, 246.0];
const V_TOP: [f32; 3] = [183.0, 156.0, 255.0];
const V_BOTTOM: [f32; 3] = [109.0, 141.0, 255.0];
const STAR: [f32; 3] = [246.0, 196.0, 83.0];
const EDGE_WIDTH: f32 = 0.022;

fn rounded_square(x: f32, y: f32) -> f32 {
   let half = 0.46;
   let radius = 0.22;
   let qx = (x - 0.5).abs() - (half - radius);
   let qy = (y - 0.5).abs() - (half - radius);
   let outside = qx.max(0.0).hypot(qy.max(0.0));
   outside + qx.max(qy).min(0.0) - radius
}

fn capsule(x: f32, y: f32, from: (f32, f32), to: (f32, f32), width: f32) -> f32 {
   let (px, py) = (x - from.0, y - from.1);
   let (bx, by) = (to.0 - from.0, to.1 - from.1);
   let t = ((px * bx + py * by) / (bx * bx + by * by)).clamp(0.0, 1.0);
   (px - bx * t).hypot(py - by * t) - width
}

fn sparkle(x: f32, y: f32, center: (f32, f32), size: f32) -> bool {
   let dx = (x - center.0).abs() / size;
   let dy = (y - center.1).abs() / size;
   dx.sqrt() + dy.sqrt() <= 1.0
}

fn v_mark(x: f32, y: f32) -> bool {
   let width = 0.066;
   let left = capsule(x, y, (0.29, 0.40), (0.5, 0.78), width);
   let right = capsule(x, y, (0.71, 0.40), (0.5, 0.78), width);
   left <= 0.0 || right <= 0.0
}

fn star(x: f32, y: f32) -> bool {
   sparkle(x, y, (0.5, 0.26), 0.13)
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
   [
      a[0] + (b[0] - a[0]) * t,
      a[1] + (b[1] - a[1]) * t,
      a[2] + (b[2] - a[2]) * t,
   ]
}

#[must_use]
pub fn render(size: u32) -> Vec<u32> {
   let mut out = Vec::with_capacity((size * size) as usize);
   let step = 1.0 / (size * SAMPLES) as f32;
   let total = (SAMPLES * SAMPLES) as f32;
   for py in 0..size {
      for px in 0..size {
         let mut fill = 0.0_f32;
         let mut color = [0.0_f32; 3];
         for sy in 0..SAMPLES {
            for sx in 0..SAMPLES {
               let x = (px * SAMPLES + sx) as f32 * step + step / 2.0;
               let y = (py * SAMPLES + sy) as f32 * step + step / 2.0;
               let shape = rounded_square(x, y);
               if shape > 0.0 {
                  continue;
               }
               fill += 1.0;
               let sample = if star(x, y) {
                  STAR
               } else if v_mark(x, y) {
                  mix(V_TOP, V_BOTTOM, ((y - 0.40) / 0.38).clamp(0.0, 1.0))
               } else if shape > -EDGE_WIDTH {
                  mix(TILE_TOP, EDGE, 0.85 - 0.5 * ((x + y) / 2.0))
               } else {
                  mix(TILE_TOP, TILE_BOTTOM, ((x + y) / 2.0).clamp(0.0, 1.0))
               };
               color = [
                  color[0] + sample[0],
                  color[1] + sample[1],
                  color[2] + sample[2],
               ];
            }
         }
         if fill <= 0.0 {
            out.push(0);
            continue;
         }
         let alpha = fill / total;
         let channel = |value: f32| value.round().clamp(0.0, 255.0) as u32;
         out.push(
            channel(alpha * 255.0) << 24
               | channel(color[0] / fill) << 16
               | channel(color[1] / fill) << 8
               | channel(color[2] / fill),
         );
      }
   }
   out
}

#[cfg(test)]
mod tests {
   use super::render;

   #[test]
   fn logo_has_a_dark_tile_a_violet_v_and_a_gold_star() {
      let size = 64;
      let pixels = render(size);
      let at = |x: f32, y: f32| {
         pixels[(y * size as f32) as usize * size as usize + (x * size as f32) as usize]
      };
      let rgb = |pixel: u32| ((pixel >> 16) & 0xFF, (pixel >> 8) & 0xFF, pixel & 0xFF);
      assert_eq!(pixels.len(), (size * size) as usize);
      assert_eq!(pixels[0] >> 24, 0);
      let (r, g, b) = rgb(at(0.5, 0.72));
      assert!(b > 200 && r > 90 && g < 180, "v is violet: {r} {g} {b}");
      let (r, g, b) = rgb(at(0.5, 0.26));
      assert!(r > 200 && g > 150 && b < 120, "star is gold: {r} {g} {b}");
      let (r, g, b) = rgb(at(0.2, 0.6));
      assert!(r < 40 && g < 40 && b < 70, "tile is dark: {r} {g} {b}");
      assert!(at(0.2, 0.6) >> 24 == 0xFF);
   }
}
