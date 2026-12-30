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
pub const ONLY_INTEL: &str = "this isn't looked up on arm64 so far";

pub const LINE_STEP: f64 = 53.0 / 3.0;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Wheel {
   pub list:           usize,
   pub gliding:        Option<usize>,
   pub line_step:      usize,
   pub step:           Option<f64>,
   pub height_of_line: usize,
}

pub fn wheel(ix: &CodeMap<'_>) -> Found<Wheel> {
   match (ix.image.format, ix.isa) {
      (Format::Elf, Isa::X86_64 { .. }) => {},
      (Format::Elf, Isa::Aarch64) => return Err(ONLY_INTEL.to_owned()),
      _ => return Err(ONLY_LINUX.to_owned()),
   }
   let line_steps = ix.text(&LINE_STEP.to_le_bytes()).into_iter();
   let line_steps = line_steps.filter(|&at| ix.each_load(at..at + 8).next().is_some());
   let line_step = line_steps.agreed("a wheel line of 53/3 px")?;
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
      height_of_line: height_of_line(ix, &steps)?,
   })
}

fn notch(ix: &CodeMap<'_>, steps: &[Step]) -> Option<f64> {
   let mut steps_back = steps
      .iter()
      .filter_map(|step| step.op.reads_global())
      .filter_map(|at| ix.double(at))
      .filter(|&back| back > -100.0 && back < -1.0 && back.fract() == 0.0)
      .collect::<Vec<_>>();
   steps_back.dedup();
   steps_back.into_iter().lone().map(|back| -back)
}

fn height_of_line(ix: &CodeMap<'_>, steps: &[Step]) -> Found<usize> {
   const THREE_LINES: f32 = 3.0;
   const TAG_IF_NONE: u64 = 9;
   let loads_three =
      |step: &&Step| step.op.reads_global().and_then(|at| ix.float(at)) == Some(THREE_LINES);
   let round = steps
      .iter()
      .skip_while(|step| !loads_three(step))
      .find_map(|step| step.op.callee())
      .ok_or("how the wheel tells its notches can't be read")?;
   ix.funcs(ix.call_sites(round))
      .filter(|func| {
         func.has(|op| op == Op::Jump(round))
            && func.has(|op| {
               matches!(op, Op::Cmp {
                  value: TAG_IF_NONE,
                  ..
               })
            })
      })
      .one("Window::line_height")
      .map(|func| func.start)
}
