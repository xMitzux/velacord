use iced_x86::{
   Decoder,
   DecoderOptions,
   Mnemonic,
   Register,
};

use super::menu::TargetMenu;
use crate::{
   Found,
   index::{
      Index,
      Isa,
      Op,
      Value,
   },
   one,
};

const PICK_NOTE: &[u8] = b"stream quality";
const MOST_PICK_BYTES: usize = 0x100;
const MOST_STACK_ARGS: usize = 4;
const MOST_HEAD_BYTES: usize = 0x80;
const HEAD_STEPS: usize = 24;
const VEC_LEN: u64 = 0x10;
const BOXED_VEC: u64 = 0x28;
const MOST_BOX_BYTES: usize = 0x100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct QualityMenu {
   pub rows:    usize,
   pub pick:    usize,
   pub checked: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StartMenu {
   pub build: usize,
   pub boxed: usize,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct StreamMenus {
   pub quality: Found<QualityMenu>,
   pub start:   Found<StartMenu>,
   pub watched: Found<usize>,
   pub camera:  Found<TargetMenu>,
}

fn loader(ix: &Index<'_>, what: &str, needles: &[&[u8]]) -> Found<usize> {
   let mut kept: Option<Vec<usize>> = None;
   for needle in needles {
      let mut found = ix
         .text(needle)
         .into_iter()
         .flat_map(|hit| ix.loads_of(hit..hit + 1))
         .filter_map(|(site, _)| Some(ix.function(site)?.start))
         .collect::<Vec<_>>();
      found.sort_unstable();
      found.dedup();
      kept = Some(match kept {
         Some(kept) => kept.into_iter().filter(|at| found.contains(at)).collect(),
         None => found,
      });
   }
   let at = one(what, &kept.unwrap_or_default())?;
   super::hookable(ix, at)?;
   if super::stack_arity(ix, &ix.func(at)?).is_some_and(|args| args > MOST_STACK_ARGS) {
      return Err(format!("{what} takes too many arguments"));
   }
   Ok(at)
}

fn checked_at(ix: &Index<'_>, props_new: usize) -> Found<usize> {
   let checked = ix.isa.arg(3).ok_or("no fourth argument register")?;
   let found = ix
      .func(props_new)?
      .steps()
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Store {
               value: Value::Reg(value),
               offset,
               size: 1,
               ..
            } if value == checked => usize::try_from(offset).ok(),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   one("the mark of a picked menu row", &found)
}

fn quality(ix: &Index<'_>, props_new: usize) -> Found<QualityMenu> {
   let rows = loader(ix, "the stream quality menu", &[
      b"STREAM_FPS_OPTION",
      b"STREAM_RESOLUTION",
   ])?;
   let pick = loader(ix, "the stream quality choice", &[PICK_NOTE])?;
   let func = ix.func(pick)?;
   if func.end - func.start > MOST_PICK_BYTES {
      return Err("the stream quality choice is too big".to_owned());
   }
   Ok(QualityMenu {
      rows,
      pick,
      checked: checked_at(ix, props_new)?,
   })
}

fn boxes_vec(ix: &Index<'_>, at: usize) -> bool {
   let (Some(vec), Ok(func)) = (ix.isa.slot(), ix.func(at)) else {
      return false;
   };
   if func.end - func.start > MOST_BOX_BYTES || super::hookable(ix, at).is_err() {
      return false;
   }
   let steps = func.steps();
   let len_read = steps
      .iter()
      .take_while(|step| !matches!(step.op, Op::Call(_)))
      .any(|step| matches!(step.op, Op::Load { base, offset: 0x10, size: 8, .. } if base == vec));
   len_read
      && steps.iter().any(|step| {
         matches!(step.op, Op::Imm {
            value: BOXED_VEC,
            ..
         })
      })
}

fn start(ix: &Index<'_>) -> Found<StartMenu> {
   let build = loader(ix, "the menu before a stream starts", &[
      b"stream-option-mute",
      b"advanced-items",
   ])?;
   let mut found = ix
      .func(build)?
      .calls()
      .into_iter()
      .filter(|&at| boxes_vec(ix, at))
      .collect::<Vec<_>>();
   found.sort_unstable();
   found.dedup();
   Ok(StartMenu {
      build,
      boxed: one("the rows of the menu before a stream starts", &found)?,
   })
}

fn takes_vec(ix: &Index<'_>, at: usize, item_size: usize) -> bool {
   let Some(vec) = ix.isa.slot_arg(0) else {
      return false;
   };
   let Ok(func) = ix.func(at) else {
      return false;
   };
   let len = (func.end - func.start).min(MOST_HEAD_BYTES);
   let Some(bytes) = ix.image.read(at, len) else {
      return false;
   };
   Decoder::with_ip(64, bytes, at as u64, DecoderOptions::NONE)
      .into_iter()
      .take(HEAD_STEPS)
      .any(|insn| {
         insn.mnemonic() == Mnemonic::Imul
            && insn.op_count() == 3
            && usize::try_from(insn.immediate(2)).is_ok_and(|size| size == item_size)
            && insn.memory_displacement64() == VEC_LEN
            && insn.memory_index() == Register::None
            && insn.memory_base() == Register::RAX + u32::from(vec)
      })
      && super::hookable(ix, at).is_ok()
}

fn camera(ix: &Index<'_>, item_size: usize) -> Found<TargetMenu> {
   let build = loader(ix, "the camera menu", &[b"video-settings"])?;
   let mut steps = ix
      .func(build)?
      .calls()
      .into_iter()
      .filter(|&at| takes_vec(ix, at, item_size))
      .collect::<Vec<_>>();
   steps.sort_unstable();
   steps.dedup();
   Ok(TargetMenu {
      build,
      rows: one("the camera menu rows step", &steps)?,
      id_from: 0,
      plain: None,
   })
}

pub fn stream_menus(ix: &Index<'_>, item_size: usize, props_new: usize) -> Found<StreamMenus> {
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Err("stream menus are x86-64 only".to_owned());
   }
   let menus = StreamMenus {
      quality: quality(ix, props_new),
      start:   start(ix),
      watched: loader(ix, "the menu of a watched stream", &[
         b"STREAM_FIT_CONTAIN",
         b"STREAM_REPORT_PROBLEM_MENU_ITEM",
      ]),
      camera:  camera(ix, item_size),
   };
   match (&menus.quality, &menus.start, &menus.watched, &menus.camera) {
      (Err(quality), Err(start), Err(watched), Err(camera)) => {
         Err(format!("{quality}; {start}; {watched}; {camera}"))
      },
      _ => Ok(menus),
   }
}
