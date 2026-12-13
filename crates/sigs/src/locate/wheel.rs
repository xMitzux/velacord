use phoenix_hook::image::Format;

use crate::{
   Found,
   index::{
      Index,
      Isa,
      Op,
   },
};

pub const LINUX_ONLY: &str = "Linux only";
pub const X86_ONLY: &str = "arm64 not supported yet";

pub const PER_LINE: f64 = 53.0 / 3.0;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Wheel {
   pub list:        usize,
   pub glide:       Option<usize>,
   pub per_line:    usize,
   pub step:        Option<f64>,
   pub line_height: usize,
}

pub fn wheel(ix: &Index<'_>) -> Found<Wheel> {
   if ix.image.format != Format::Elf {
      return Err(LINUX_ONLY.to_owned());
   }
   if ix.isa == Isa::Aarch64 {
      return Err(X86_ONLY.to_owned());
   }
   let mut constants = ix
      .text(&PER_LINE.to_le_bytes())
      .into_iter()
      .filter(|&at| !ix.loaders(at..at + 8).is_empty())
      .collect::<Vec<_>>();
   constants.sort_unstable();
   constants.dedup();
   let per_line = crate::one("53/3 px per wheel line", &constants)?;
   let loaders = || ix.loaders(per_line..per_line + 8);
   let list = loaders()
      .and(&ix.source("virtual_list/scroll.rs"))
      .one("message list wheel handler")?;
   let glide = loaders()
      .and(&ix.source("components/wheel_glide.rs"))
      .one("wheel glide handler")
      .ok()
      .map(|func| func.start);
   let steps = list.steps();
   let f32_at = |at: usize| {
      ix.image
         .read(at, 4)
         .and_then(|bytes| bytes.try_into().ok())
         .map(f32::from_le_bytes)
   };
   let f64_at = |at: usize| {
      ix.image
         .read(at, 8)
         .and_then(|bytes| bytes.try_into().ok())
         .map(f64::from_le_bytes)
   };
   let loads_three =
      |op| matches!(op, Op::Global { target, store: false } if f32_at(target) == Some(3.0));
   let round = steps
      .iter()
      .position(|step| loads_three(step.op))
      .and_then(|at| {
         steps[at..].iter().find_map(|step| {
            match step.op {
               Op::Call(callee) => Some(callee),
               _ => None,
            }
         })
      })
      .ok_or("the wheel handler's notch test did not decode")?;
   let mut negative = steps
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Global {
               target,
               store: false,
            } => f64_at(target),
            _ => None,
         }
      })
      .filter(|&value| value < -1.0 && value > -100.0 && value.fract() == 0.0)
      .collect::<Vec<_>>();
   negative.dedup();
   let step = match negative.as_slice() {
      [value] => Some(-value),
      _ => None,
   };
   Ok(Wheel {
      list: list.start,
      glide,
      per_line,
      step,
      line_height: line_height(ix, round)?,
   })
}

fn line_height(ix: &Index<'_>, round: usize) -> Found<usize> {
   let mut found = ix
      .call_sites(round)
      .into_iter()
      .filter_map(|site| ix.function(site))
      .filter(|func| {
         let steps = func.steps();
         steps.iter().any(|step| step.op == Op::Jump(round))
            && steps
               .iter()
               .any(|step| matches!(step.op, Op::Cmp { value: 9, .. }))
      })
      .map(|func| func.start)
      .collect::<Vec<_>>();
   found.sort_unstable();
   found.dedup();
   crate::one("Window::line_height", &found)
}
