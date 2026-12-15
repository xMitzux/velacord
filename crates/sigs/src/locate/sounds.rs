use std::collections::BTreeSet;

use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      op::Native,
   },
   one,
};

pub fn play(ix: &Index<'_>) -> Found<usize> {
   const FILE: &[u8] = b"\x07sounds/\xC0\x04.mp3\0";
   let notify = ix
      .literal(b"notification sound: playing")
      .one("notification sound")?;
   let near = [notify.start]
      .into_iter()
      .chain(notify.calls())
      .chain(notify.callers().iter().map(|caller| caller.start))
      .filter_map(|at| ix.func(at).ok())
      .flat_map(|func| func.calls())
      .collect::<BTreeSet<_>>();
   let players = ix
      .funcs(
         ix.text(FILE)
            .into_iter()
            .flat_map(|file| ix.loads_of(file..file + 1))
            .map(|(site, _)| site),
      )
      .iter()
      .filter(|func| near.contains(&func.start) && volume(ix, func) == Volume::Saved)
      .map(|func| func.start)
      .collect::<Vec<_>>();
   one("sound player that keeps its volume", &players)
}

const fn volume_register(isa: Isa) -> u8 {
   match isa {
      Isa::X86_64 { win64: true } => 3,
      _ => 0,
   }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Volume {
   Untouched,
   Saved,
   Clobbered,
}

const HEAD: usize = 64;

fn volume(ix: &Index<'_>, func: &Func<'_>) -> Volume {
   match ix.isa {
      Isa::X86_64 { .. } => x86::volume(ix, func),
      Isa::Aarch64 => arm64::volume(func),
      Isa::Thumb2 => Volume::Clobbered,
   }
}

mod x86 {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      Mnemonic,
      OpKind,
      Register,
   };

   use super::{
      HEAD,
      Volume,
      volume_register,
   };
   use crate::index::{
      Func,
      Index,
   };

   pub(super) fn volume(ix: &Index<'_>, func: &Func<'_>) -> Volume {
      let Some(code) = ix.image.read(func.start, func.size()) else {
         return Volume::Clobbered;
      };
      let register = Register::XMM0 + u32::from(volume_register(ix.isa));
      let mut decoder = Decoder::with_ip(64, code, func.start as u64, DecoderOptions::NONE);
      for _ in 0..HEAD {
         if !decoder.can_decode() {
            break;
         }
         let insn = decoder.decode();
         if insn.mnemonic() == Mnemonic::Ret {
            break;
         }
         if insn.is_invalid() {
            return Volume::Clobbered;
         }
         let names =
            |op: u32| insn.op_kind(op) == OpKind::Register && insn.op_register(op) == register;
         if !(0..insn.op_count()).any(names) {
            continue;
         }
         let moves = matches!(
            insn.mnemonic(),
            Mnemonic::Movaps | Mnemonic::Movups | Mnemonic::Movss
         );
         return if moves && !names(0) {
            Volume::Saved
         } else {
            Volume::Clobbered
         };
      }
      Volume::Untouched
   }
}

mod arm64 {
   use phoenix_hook::arm64::Insn;

   use super::{
      HEAD,
      Native,
      Volume,
   };
   use crate::index::Func;

   pub(super) fn volume(func: &Func<'_>) -> Volume {
      for step in func.flat_steps().into_iter().take(HEAD) {
         let Native::Arm64(Insn::Other(word)) = step.native else {
            continue;
         };
         if let Some(fate) = fate(word) {
            return fate;
         }
      }
      Volume::Untouched
   }

   fn fate(word: u32) -> Option<Volume> {
      let field = |at: u32| (word >> at) & 0x1F;
      let load_store = word & 0x0A00_0000 == 0x0800_0000 && word & 0x0400_0000 != 0;
      let data = word & 0x0E00_0000 == 0x0E00_0000;
      if !load_store && !data {
         return None;
      }
      let named = if load_store {
         field(0) == 0 || (word & 0x3800_0000 == 0x2800_0000 && field(10) == 0)
      } else {
         field(0) == 0 || field(5) == 0 || field(16) == 0 || field(10) == 0
      };
      if !named {
         return None;
      }
      let saved = (word & 0xFFFF_FC00 == 0x1E20_4000 && field(5) == 0 && field(0) != 0)
         || (word & 0xBFE0_FC00 == 0x0EA0_1C00 && field(5) == 0 && field(16) == 0 && field(0) != 0)
         || word & 0xFFC0_0000 == 0xBD00_0000
         || word & 0xFFE0_0C00 == 0xBC00_0000
         || (word & 0xFC40_0000 == 0x2C00_0000 && (word >> 23) & 3 != 0);
      Some(if saved {
         Volume::Saved
      } else {
         Volume::Clobbered
      })
   }
}
