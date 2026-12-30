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
      CodeMap,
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
const STEPS_IN_HEAD: usize = 24;
const LENGTH_OF_VEC: u64 = 0x10;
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

fn loader(ix: &CodeMap<'_>, what: &str, needles: &[&[u8]]) -> Found<usize> {
   let at = one(what, &ix.loading_every(needles))?;
   super::hookable(ix, at)?;
   if super::arguments_on_stack(ix, &ix.func(at)?).is_some_and(|args| args > MOST_STACK_ARGS) {
      return Err(format!("{what} takes too many arguments"));
   }
   Ok(at)
}

fn checked_at(ix: &CodeMap<'_>, props_new: usize) -> Found<usize> {
   let checked = ix
      .isa
      .arg(3)
      .ok_or("the fourth argument isn't in a register")?;
   let found = ix
      .func(props_new)?
      .steps()
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Store {
               value: Value::Reg(value),
               disp,
               size: 1,
               ..
            } if value == checked => usize::try_from(disp).ok(),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   one("the mark of a picked menu row", &found)
}

fn quality(ix: &CodeMap<'_>, props_new: usize) -> Found<QualityMenu> {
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

fn boxes_vec(ix: &CodeMap<'_>, at: usize) -> bool {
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
      .any(|step| matches!(step.op, Op::Load { base, disp: 0x10, size: 8, .. } if base == vec));
   len_read
      && steps.iter().any(|step| {
         matches!(step.op, Op::Imm {
            value: BOXED_VEC,
            ..
         })
      })
}

fn start(ix: &CodeMap<'_>) -> Found<StartMenu> {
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
   crate::distinct(&mut found);
   Ok(StartMenu {
      build,
      boxed: one("the rows of the menu before a stream starts", &found)?,
   })
}

fn takes_vec(ix: &CodeMap<'_>, at: usize, item_size: usize) -> bool {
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
      .take(STEPS_IN_HEAD)
      .any(|insn| {
         insn.mnemonic() == Mnemonic::Imul
            && insn.op_count() == 3
            && usize::try_from(insn.immediate(2)).is_ok_and(|size| size == item_size)
            && insn.memory_displacement64() == LENGTH_OF_VEC
            && insn.memory_index() == Register::None
            && insn.memory_base() == Register::RAX + u32::from(vec)
      })
      && super::hookable(ix, at).is_ok()
}

fn camera(ix: &CodeMap<'_>, item_size: usize) -> Found<TargetMenu> {
   let build = loader(ix, "the camera menu", &[b"video-settings"])?;
   let mut steps = ix
      .func(build)?
      .calls()
      .into_iter()
      .filter(|&at| takes_vec(ix, at, item_size))
      .collect::<Vec<_>>();
   crate::distinct(&mut steps);
   Ok(TargetMenu {
      build,
      rows: one("the step that makes the camera menu's rows", &steps)?,
      id_from: 0,
      plain: None,
   })
}

pub fn stream_menus(ix: &CodeMap<'_>, item_size: usize, props_new: usize) -> Found<StreamMenus> {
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
   let refusals = [
      menus.quality.as_ref().err(),
      menus.start.as_ref().err(),
      menus.watched.as_ref().err(),
      menus.camera.as_ref().err(),
   ];
   let refusals = refusals.into_iter().flatten().cloned().collect::<Vec<_>>();
   if refusals.len() < 4 {
      return Ok(menus);
   }
   Err(refusals.join("; "))
}
