use phoenix_hook::image::Format;

use crate::{
   Found,
   index::{
      CodeMap,
      Isa,
      Op,
      Step,
   },
   pick::Pick,
};

pub const ONLY_LINUX: &str = "Linux only";
pub const ONLY_INTEL: &str = "arm64 not supported yet";

pub const LINE_STEP: f64 = 53.0 / 3.0;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Wheel {
   pub list:        usize,
   pub gliding:     Option<usize>,
   pub line_step:   usize,
   pub step:        Option<f64>,
   pub line_height: usize,
}

pub fn wheel(ix: &CodeMap<'_>) -> Found<Wheel> {
   if ix.image.format != Format::Elf {
      return Err(ONLY_LINUX.to_owned());
   }
   if ix.isa == Isa::Aarch64 {
      return Err(ONLY_INTEL.to_owned());
   }
   let line_step = ix
      .text(&LINE_STEP.to_le_bytes())
      .into_iter()
      .filter(|&at| !ix.loaders(at..at + 8).is_empty())
      .agreed("53/3 px per wheel line")?;
   let scales_in = |file: &str| {
      let users = ix.loaders(line_step..line_step + 8);
      users.and(&ix.source(file)).one(file)
   };
   let list = scales_in("virtual_list/scroll.rs")?;
   let steps = list.steps();
   Ok(Wheel {
      list: list.start,
      gliding: scales_in("components/wheel_glide.rs")
         .ok()
         .map(|func| func.start),
      line_step,
      step: notch(ix, &steps),
      line_height: line_height(ix, &steps)?,
   })
}

const fn read_constant(step: &Step) -> Option<usize> {
   match step.op {
      Op::Global {
         target,
         store: false,
      } => Some(target),
      _ => None,
   }
}

fn notch(ix: &CodeMap<'_>, steps: &[Step]) -> Option<f64> {
   let mut steps_back = steps
      .iter()
      .filter_map(read_constant)
      .filter_map(|at| ix.double(at))
      .filter(|&back| back > -100.0 && back < -1.0 && back.fract() == 0.0)
      .collect::<Vec<_>>();
   steps_back.dedup();
   steps_back.into_iter().lone().map(|back| -back)
}

fn line_height(ix: &CodeMap<'_>, steps: &[Step]) -> Found<usize> {
   const THREE_LINES: f32 = 3.0;
   const FALLBACK_TAG: u64 = 9;
   let loads_three =
      |step: &&Step| read_constant(step).and_then(|at| ix.float(at)) == Some(THREE_LINES);
   let round = steps
      .iter()
      .skip_while(|step| !loads_three(step))
      .find_map(|step| step.op.callee())
      .ok_or("the wheel handler's notch test did not decode")?;
   ix.funcs(ix.call_sites(round))
      .filter(|func| {
         func.has(|op| op == Op::Jump(round))
            && func.has(|op| {
               matches!(op, Op::Cmp {
                  value: FALLBACK_TAG,
                  ..
               })
            })
      })
      .one("Window::line_height")
      .map(|func| func.start)
}
