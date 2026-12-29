use std::sync::OnceLock;

use phoenix_hook::image::Image;

type PositionFn = unsafe extern "C" fn(*mut Place, *const u8, usize, f32) -> *mut Place;

const SLACK: f32 = 1.0;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Place {
   found: u32,
   x:     f32,
   y:     f32,
}

struct Text {
   position: PositionFn,
   layout:   usize,
   width:    usize,
}

static TEXT: OnceLock<Text> = OnceLock::new();

pub fn install(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   let found = match crate::located::TEXT_END.get(ix) {
      Ok(found) => found,
      Err(err) => {
         log::info!("text end: {err}, right-to-left names stay as Discord draws them");
         return;
      },
   };
   let text = Text {
      position: unsafe { std::mem::transmute::<usize, PositionFn>(found.position) },
      layout:   found.layout,
      width:    found.width,
   };
   if TEXT.set(text).is_err() {
      return;
   }
   for &site in &found.sites {
      if let Err(err) = unsafe { image.hook_call(site, &[], end_detour as *const () as usize) } {
         log::warn!("text end at {site:#x}: {err}");
      }
   }
}

unsafe extern "C" fn end_detour(
   out: *mut Place,
   line: *const u8,
   index: usize,
   line_height: f32,
) -> *mut Place {
   let text = TEXT.wait();
   let kept = unsafe { (text.position)(out, line, index, line_height) };
   let end = unsafe { &mut *out };
   if end.found & 1 == 1 {
      let width = unsafe {
         let layout = line.add(text.layout).cast::<*const u8>().read();
         layout.add(text.width).cast::<f32>().read()
      };
      end.x = right_edge(end.x, index, width, |index| {
         let mut place = Place::default();
         unsafe { (text.position)(&raw mut place, line, index, 1.0) };
         (place.found & 1 == 1).then_some((place.x, place.y))
      });
   }
   kept
}

fn right_edge(end: f32, index: usize, width: f32, at: impl Fn(usize) -> Option<(f32, f32)>) -> f32 {
   if width - end <= SLACK {
      return end;
   }
   let Some((_, last)) = at(index) else {
      return end;
   };
   if last < 0.5 {
      return width;
   }
   if end > SLACK && at(0).is_none_or(|(start, _)| start <= SLACK) {
      return end;
   }
   let (mut low, mut high) = (0, index);
   while low < high {
      let middle = low.midpoint(high);
      if at(middle).is_some_and(|(_, line)| line + 0.5 >= last) {
         high = middle;
      } else {
         low = middle + 1;
      }
   }
   at(low).map_or(end, |(start, _)| end.max(start))
}

#[cfg(test)]
mod tests {
   use super::right_edge;

   const LETTER: f32 = 10.0;

   fn text(lines: &'static [usize], leftward: bool) -> impl Fn(usize) -> Option<(f32, f32)> {
      move |index| {
         let (mut start, mut row) = (0, 0);
         while row + 1 < lines.len() && index >= start + lines[row] {
            start += lines[row];
            row += 1;
         }
         let before = (index - start) as f32 * LETTER;
         let x = if leftward {
            lines[row] as f32 * LETTER - before
         } else {
            before
         };
         Some((x, row as f32))
      }
   }

   fn edge(lines: &'static [usize], leftward: bool) -> f32 {
      let at = text(lines, leftward);
      let count = lines.iter().sum::<usize>();
      let end = at(count).unwrap().0;
      right_edge(end, count, count as f32 * LETTER, at)
   }

   #[test]
   fn a_name_read_from_the_left_keeps_its_end() {
      assert_eq!(edge(&[8], false), 80.0);
      assert_eq!(edge(&[8, 3], false), 30.0);
      assert_eq!(edge(&[8, 7, 1], false), 10.0);
      assert_eq!(edge(&[0], false), 0.0);
   }

   #[test]
   fn a_name_read_from_the_right_ends_at_its_right_edge() {
      assert_eq!(edge(&[8], true), 80.0);
      assert_eq!(edge(&[8, 3], true), 30.0);
      assert_eq!(edge(&[8, 7, 1], true), 10.0);
   }

   #[test]
   fn a_line_that_only_ends_leftward_reaches_its_full_width() {
      assert_eq!(right_edge(40.0, 8, 80.0, |_| Some((40.0, 0.0))), 80.0);
   }

   #[test]
   fn a_place_that_cannot_be_read_changes_nothing() {
      assert_eq!(right_edge(0.0, 8, 80.0, |_| None), 0.0);
   }
}
