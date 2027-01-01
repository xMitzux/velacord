use std::collections::HashSet;

use phoenix_hook::image::Format;

use super::{
   quads,
   shaders,
};
use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Isa,
      Reg,
      RegSet,
      Step,
      compared,
      passes,
   },
   locate::arguments_on_stack,
   pick::Pick,
};

const PTR: usize = 8;
const LEN: usize = 0x10;
const LIST: usize = 0x18;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ScenePaint {
   pub quads:   usize,
   pub shadows: Option<usize>,
   pub draw:    usize,
   pub entry:   usize,
   #[serde(default)]
   pub clips:   Option<usize>,
   #[serde(default)]
   pub layers:  Option<SceneLayers>,
   #[serde(default)]
   pub kept:    Option<KeptFrame>,
}

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct KeptFrame {
   pub forget:   usize,
   pub frame:    usize,
   pub is_stale: usize,
}

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct SceneLayers {
   pub list: usize,
   pub size: usize,
}

pub fn draws_scene(ix: &CodeMap<'_>) -> Found<ScenePaint> {
   match ix.image.format {
      Format::MachO => drawn_by_metal(ix),
      _ => drawn_as_described(ix),
   }
}

fn drawn_by_metal(ix: &CodeMap<'_>) -> Found<ScenePaint> {
   const DEPTH: usize = 3;
   let draw = ix
      .text_users(b"draw() called on headless renderer")
      .one("MetalRenderer::draw")?;
   let drawing = ix.reached([draw.start], usize::MAX, DEPTH);
   let drawing = drawing.collect::<Vec<_>>();
   let quads = drawing.iter().filter_map(|func| quads::offset(ix, func));
   let quads = quads.agreed("Scene::quads offset")?;
   confirm_quads(ix)?;
   Ok(ScenePaint {
      draw: draw.start,
      entry: draw.start,
      quads,
      shadows: None,
      clips: None,
      layers: layers(ix, &draw, quads),
      kept: None,
   })
}

fn drawn_as_described(ix: &CodeMap<'_>) -> Found<ScenePaint> {
   let described = Described::find(ix)?;
   let quads = described.quads;
   let draw = described.formatter.callers().one("renderer draw")?;
   let scene = ix.isa.takes(1)?;
   let callees = draw.calls().into_iter().filter_map(|at| ix.func(at).ok());
   let drawing = std::iter::once(draw).chain(callees).collect::<Vec<_>>();
   let read = words_of(ix, &drawing, scene);
   let reads = |list: usize| read.contains(&(list + PTR)) || read.contains(&(list + LEN));
   if !reads(quads) {
      return Err(format!(
         "{draw:?} reads no quads at {quads:#x} of the scene"
      ));
   }
   if !drawing.iter().any(|func| quads::strides(ix, func, quads)) {
      return Err(format!("{draw:?} draws nothing of a quad's size"));
   }
   confirm_quads(ix)?;
   let shadows = described.shadows;
   let shadows = shadows.filter(|&at| reads(at) && shaders::SHADOW.is_confirmed(ix));
   let (entry, clips, kept) = if ix.isa == (Isa::X86_64 { win64: true }) {
      let entry = outermost(ix, draw, scene);
      (entry, clips(ix, &drawing[1..]), kept_frame(ix, entry))
   } else {
      (draw.start, None, None)
   };
   Ok(ScenePaint {
      draw: draw.start,
      entry,
      quads,
      shadows,
      clips,
      layers: layers(ix, &draw, quads),
      kept,
   })
}

fn confirm_quads(ix: &CodeMap<'_>) -> Found<()> {
   if shaders::QUAD.is_confirmed(ix) {
      return Ok(());
   }
   Err("no shader confirms the layout of a quad".to_owned())
}

struct Described<'ix> {
   formatter: Func<'ix>,
   quads:     usize,
   shadows:   Option<usize>,
}

impl<'ix> Described<'ix> {
   fn find(ix: &'ix CodeMap<'_>) -> Found<Self> {
      const TEXT: &[u8] = b"scene too large:";
      const LONGEST: usize = 0x100;
      const COUNT: u8 = 0xC0;
      let text = ix.text(TEXT).into_iter().single("scene template")?;
      let starts = text.saturating_sub(1)..text + 1;
      let formatter = ix.loaders(starts.clone()).one("scene formatter")?;
      let named = ix.image.read(text + TEXT.len(), LONGEST);
      let named = named.ok_or("the scene template is cut off")?;
      let named = named.split(|&byte| byte == 0).next().unwrap_or_default();
      let lists = named.split(|&byte| byte == COUNT).skip(1);
      let lists = lists.collect::<Vec<_>>();
      let place = |name: &[u8]| {
         let holds = |list: &&[u8]| list.windows(name.len()).any(|part| part == name);
         lists.iter().position(holds)
      };
      let quads_at = place(b"quads").ok_or("quads aren't counted in the scene's template")?;
      let shadows_at = place(b"shadows");

      let steps = formatter.steps();
      let opening = steps.iter().take_while(|step| {
         let address = step.op.address();
         !address.is_some_and(|(_, target)| starts.contains(&target))
      });
      let read = (1..3).filter_map(|index| ix.isa.arg(index)).map(|scene| {
         let words = opening.clone().filter_map(|step| step.op.loads_word());
         let lens = words.filter(|(_, from)| from.base == scene);
         let lists = lens.filter_map(|(_, from)| from.field()?.checked_sub(LEN));
         lists.collect::<Vec<_>>()
      });
      let read = read.filter(|read| read.len() == lists.len());
      let (quads, shadows) = read
         .map(|read| (read[quads_at], shadows_at.map(|at| read[at])))
         .agreed("Scene::quads offset")?;
      Ok(Self {
         formatter,
         quads,
         shadows,
      })
   }
}

fn words_of(ix: &CodeMap<'_>, funcs: &[Func<'_>], scene: Reg) -> HashSet<usize> {
   let mut words = HashSet::new();
   for func in funcs {
      let body = Body::given(ix, func.steps(), &[(scene, 0)]);
      for (step, base) in body.steps.iter().zip(body.from_given()) {
         let read = step.op.loads().filter(|(_, from)| from.size == 8);
         words.extend(read.filter_map(|(_, from)| usize::try_from(base? + from.disp).ok()));
      }
   }
   words
}

fn layers(ix: &CodeMap<'_>, draw: &Func<'_>, quads: usize) -> Option<SceneLayers> {
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return None;
   }
   let code = ix.image.read(draw.start, draw.size())?;
   let layers = layers_in(code, draw.start as u64)?;
   let read = words_of(ix, &[*draw], ix.isa.arg(1)?);
   (quads + LIST <= layers.size && read.contains(&(layers.list + PTR))).then_some(layers)
}

fn layers_in(code: &[u8], ip: u64) -> Option<SceneLayers> {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      Mnemonic,
      OpKind,
      Register,
   };
   let insns = Decoder::with_ip(64, code, ip, DecoderOptions::NONE).into_iter();
   let sizes = insns.filter(|insn| {
      insn.mnemonic() == Mnemonic::Imul
         && insn.op_count() == 3
         && (insn.op1_kind(), insn.op2_kind()) == (OpKind::Memory, OpKind::Immediate32to64)
         && insn.memory_index() == Register::None
   });
   let layers = sizes.filter_map(|insn| {
      let size = usize::try_from(insn.immediate(2)).ok()?;
      let len = usize::try_from(insn.memory_displacement64()).ok()?;
      let list = len.checked_sub(LEN)?;
      let fits = [size, list].iter().all(|at| at.is_multiple_of(8)) && list + LIST <= size;
      fits.then_some(SceneLayers { list, size })
   });
   layers.settled().into_iter().lone()
}

fn outermost(ix: &CodeMap<'_>, draw: Func<'_>, scene: Reg) -> usize {
   const CLIMBS: usize = 6;
   const ARGUMENT_LIMIT: usize = 4;
   let hands_on =
      |caller: &Func<'_>, callee: usize| passes(ix.isa, &caller.steps(), scene, callee, scene);
   let mut entry = draw;
   for _ in 0..CLIMBS {
      let callers = entry
         .callers()
         .filter(|caller| caller.start != entry.start && hands_on(caller, entry.start));
      let caller = callers.into_iter().lone();
      let caller = caller
         .filter(|caller| arguments_on_stack(ix, caller).is_none_or(|args| args <= ARGUMENT_LIMIT));
      let Some(caller) = caller else {
         break;
      };
      entry = caller;
   }
   entry.start
}

fn clips(ix: &CodeMap<'_>, drawing: &[Func<'_>]) -> Option<usize> {
   const TRANSFORMS: u64 = 0x400;
   const CLIPS: u64 = 0x100;
   let uploads = drawing.iter().flat_map(Func::calls).settled();
   let uploads = uploads.into_iter().filter_map(|at| ix.func(at).ok());
   let clips = uploads.flat_map(|upload| {
      let steps = upload.steps();
      let args = (0..4).filter_map(|index| ix.isa.arg(index));
      let lists = args.flat_map(|scene| {
         let words = capped_words(ix, &steps, scene);
         let has_transforms = words.iter().any(|&(_, cap)| cap == Some(TRANSFORMS));
         let read = words.iter().map(|&(at, _)| at).collect::<HashSet<_>>();
         let lens = words
            .into_iter()
            .filter(|&(_, cap)| has_transforms && cap == Some(CLIPS));
         let lists = lens.filter_map(|(len, _)| len.checked_sub(LEN));
         lists
            .filter(|list| read.contains(&(list + PTR)))
            .collect::<Vec<_>>()
      });
      lists.collect::<Vec<_>>()
   });
   clips.settled().into_iter().lone()
}

fn kept_frame(ix: &CodeMap<'_>, entry: usize) -> Option<KeptFrame> {
   let entry = ix.func(entry).ok()?;
   let code = ix.image.read(entry.start, entry.size())?;
   kept_frame_in(code, entry.start as u64)
}

fn kept_frame_in(code: &[u8], ip: u64) -> Option<KeptFrame> {
   use iced_x86::{
      Code,
      Decoder,
      DecoderOptions,
      Instruction,
      Mnemonic,
      OpKind,
      Register,
   };
   const FAR: usize = 0x400;
   let insns = Decoder::with_ip(64, code, ip, DecoderOptions::NONE)
      .into_iter()
      .filter(|insn| insn.mnemonic() != Mnemonic::Nop)
      .collect::<Vec<_>>();
   let renderer = insns
      .iter()
      .take_while(|insn| insn.mnemonic() != Mnemonic::Call)
      .filter(|insn| insn.code() == Code::Mov_r64_rm64 || insn.code() == Code::Mov_rm64_r64)
      .filter(|insn| insn.op0_kind() == OpKind::Register && insn.op1_register() == Register::RCX)
      .map(Instruction::op0_register)
      .settled()
      .into_iter()
      .lone()?;
   let field = |insn: &Instruction| {
      let is_field = insn.memory_base() == renderer && insn.memory_index() == Register::None;
      usize::try_from(insn.memory_displacement64())
         .ok()
         .filter(|_| is_field)
   };
   let kept = insns.windows(3).filter_map(|three| {
      let [place, call, mark] = three else {
         return None;
      };
      let is_told = place.mnemonic() == Mnemonic::Lea
         && place.op0_register() == Register::RCX
         && call.code() == Code::Call_rel32_64
         && mark.code() == Code::Mov_rm8_imm8
         && mark.immediate8() == 1;
      let (frame, is_stale) = (field(place)?, field(mark)?);
      let is_near = (frame..frame + FAR).contains(&is_stale);
      (is_told && is_near).then_some(KeptFrame {
         forget: usize::try_from(call.near_branch64()).ok()?,
         frame,
         is_stale,
      })
   });
   kept.settled().into_iter().lone()
}

fn capped_words(ix: &CodeMap<'_>, steps: &[Step], arg: Reg) -> Vec<(usize, Option<u64>)> {
   const NEAR: usize = 2;
   let held = RegSet::along(ix.isa, steps, arg);
   let words = steps.iter().zip(held).enumerate();
   let words = words.filter_map(|(at, (step, held))| {
      let (word, from) = step.op.loads_word()?;
      let field = from.field().filter(|_| held.has(from.base))?;
      let next = steps[at + 1..].iter().take(NEAR);
      Some((field, compared(next, word)))
   });
   words.collect()
}

#[cfg(test)]
mod tests {
   use super::*;

   const SIZE: u32 = 0x9C8;

   fn draws(len_at: u32) -> Vec<u8> {
      const MOV_R8_FROM_RDI: &[u8] = &[0x4C, 0x8B, 0x87];
      const IMUL_R9_FROM_RDI: &[u8] = &[0x4C, 0x69, 0x8F];
      let [items_at, len_at, size] = [len_at - 8, len_at, SIZE].map(u32::to_le_bytes);
      [MOV_R8_FROM_RDI, &items_at, IMUL_R9_FROM_RDI, &len_at, &size].concat()
   }

   #[test]
   fn layers_lie_where_a_len_is_scaled_by_their_size() {
      let layers = Some(SceneLayers {
         list: 0x898,
         size: 0x9C8,
      });
      assert_eq!(layers_in(&draws(0x8A8), 0), layers);
      assert_eq!(layers_in(&draws(0x8A8).repeat(2), 0), layers);
   }

   fn forgets(is_stale: u32) -> Vec<u8> {
      const LEA_RCX_FROM_R13: &[u8] = &[0x49, 0x8D, 0x8D, 0x88, 0x09, 0, 0];
      const CALL_AND_NOP: &[u8] = &[0xE8, 0, 1, 0, 0, 0x90];
      const MOV_BYTE_OF_R13: &[u8] = &[0x41, 0xC6, 0x85];
      let at = is_stale.to_le_bytes();
      [LEA_RCX_FROM_R13, CALL_AND_NOP, MOV_BYTE_OF_R13, &at, &[1]].concat()
   }

   #[test]
   fn a_kept_frame_is_forgotten_where_the_renderer_does_it() {
      const MOV_R13_RCX: &[u8] = &[0x49, 0x89, 0xCD];
      let found = |code: &[&[u8]]| kept_frame_in(&code.concat(), 0);
      let kept = Some(KeptFrame {
         forget:   3 + 7 + 5 + 0x100,
         frame:    0x988,
         is_stale: 0xAB6,
      });
      assert_eq!(found(&[MOV_R13_RCX, &forgets(0xAB6)]), kept);
      assert_eq!(found(&[&forgets(0xAB6)]), None);
      assert_eq!(found(&[MOV_R13_RCX, &forgets(0x1AB6)]), None);
      let two = [forgets(0xAB6), forgets(0xAB7)].concat();
      assert_eq!(found(&[MOV_R13_RCX, &two]), None);
   }

   #[test]
   fn layers_that_are_not_clear_stay_unknown() {
      let two_lists = [draws(0x8A8), draws(0x890)].concat();
      let behind_the_scene = draws(0x10A8);
      let without_len = &draws(0x8A8)[..7];
      for code in [&two_lists[..], &behind_the_scene, without_len] {
         assert_eq!(layers_in(code, 0), None);
      }
   }
}
