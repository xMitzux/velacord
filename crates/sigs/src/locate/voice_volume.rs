use iced_x86::{
   Decoder,
   DecoderOptions,
   Instruction,
   Mnemonic,
   OpKind,
   Register,
};

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
   },
};

const ITEM: &[u8] = b"user-volume";
const TOP: f64 = 200.0;
const CURVE: f64 = 2.8;
const ENTRY_FIELD: u64 = 0x40;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct VoiceVolume {
   pub menu_to_slider:    usize,
   pub menu_top:          usize,
   pub drawn_to_slider:   usize,
   pub keys_to_slider:    usize,
   pub keys_to_volume:    usize,
   pub dragged_to_volume: usize,
   pub picked_to_volume:  usize,
   pub keep_user:         usize,
   pub kept_user:         usize,
   pub kept_volume:       usize,
   pub user_volume:       usize,
   pub stream_volume:     usize,
   pub set_volume:        usize,
   pub volumes_of:        usize,
}

pub fn sites(ix: &CodeMap<'_>) -> Found<VoiceVolume> {
   let found = ix
      .literal(ITEM)
      .iter()
      .flat_map(|menu| menu.calls_at())
      .filter(|&(_, callee)| {
         ix.function(callee)
            .is_some_and(|func| has_constant(ix, &func, Mnemonic::Minsd, TOP))
      })
      .collect::<Vec<_>>();
   let (menu_to_slider, to_slider) = match found[..] {
      [one] => one,
      _ => {
         return Err(format!(
            "the user volume items call {} volume-to-slider functions",
            found.len()
         ));
      },
   };

   let mut drawn = Vec::new();
   let mut keys = Vec::new();
   for site in ix.call_sites(to_slider) {
      let after = decode(ix, site, site + 0x60);
      let after = after.get(1..).unwrap_or_default();
      if after
         .iter()
         .take(24)
         .any(|insn| constant(ix, insn, Mnemonic::Divss) == Some(TOP))
      {
         drawn.push(site);
      }
      if after
         .iter()
         .take(8)
         .any(|insn| constant(ix, insn, Mnemonic::Minss) == Some(TOP))
      {
         keys.push(site);
      }
   }
   let drawn_to_slider = one(&drawn, "slider drawings")?;
   let keys_to_slider = one(&keys, "slider key handlers")?;

   let keys_func = ix
      .function(keys_to_slider)
      .ok_or_else(|| format!("no function around {keys_to_slider:#x}"))?;
   let (keys_to_volume, to_volume) = keys_func
      .calls_at()
      .into_iter()
      .filter(|&(site, _)| site > keys_to_slider)
      .find(|&(_, callee)| is_to_volume(ix, callee))
      .ok_or_else(|| format!("{keys_func:?} never turns the slider back into a volume"))?;

   let dragged = ix
      .call_sites(to_volume)
      .into_iter()
      .filter(|&site| {
         ix.function(site).is_some_and(|func| {
            let code = decode(ix, func.start, func.end);
            code
               .iter()
               .position(|insn| insn.ip() as usize == site)
               .is_some_and(|at| {
                  code[at.saturating_sub(3)..at]
                     .iter()
                     .any(|insn| constant(ix, insn, Mnemonic::Mulss) == Some(TOP))
               })
         })
      })
      .collect::<Vec<_>>();
   let dragged_to_volume = one(&dragged, "slider drags")?;

   let menu = ix
      .function(menu_to_slider)
      .ok_or_else(|| format!("no function around {menu_to_slider:#x}"))?;
   let tops = menu
      .calls_at()
      .into_iter()
      .filter(|&(site, _)| site > menu_to_slider)
      .take(3)
      .filter_map(|(_, builder)| top_call(ix, &ix.function(builder)?))
      .collect::<Vec<_>>();
   let menu_top = one(&tops, "menu slider tops")?;
   let before = menu
      .calls_at()
      .into_iter()
      .filter(|&(site, _)| site < menu_to_slider)
      .collect::<Vec<_>>();
   let [.., (_, stream_reader), (_, user_reader)] = before[..] else {
      return Err("the volume menu reads no volumes".to_owned());
   };
   let user_volume = reader(ix, user_reader).ok_or("the user volume reader moved")?;
   let stream_volume = reader(ix, stream_reader).ok_or("the stream volume reader moved")?;
   if user_volume == stream_volume {
      return Err("the user and stream volume readers are the same".to_owned());
   }

   let drag = ix
      .function(dragged_to_volume)
      .ok_or_else(|| format!("no function around {dragged_to_volume:#x}"))?;
   let set_volume = drag
      .calls_at()
      .into_iter()
      .find(|&(site, _)| site > dragged_to_volume)
      .map(|(_, callee)| callee)
      .ok_or("the slider drag stores no volume")?;
   let picked = picked(ix, to_volume, set_volume, [drag.start, keys_func.start])?;
   let volumes_of = ix
      .function(set_volume)
      .and_then(|func| func.calls_at().first().map(|&(_, callee)| callee))
      .ok_or("the volume setter has no store")?;

   Ok(VoiceVolume {
      menu_to_slider,
      menu_top,
      drawn_to_slider,
      keys_to_slider,
      keys_to_volume,
      dragged_to_volume,
      picked_to_volume: picked.to_volume,
      keep_user: picked.keep,
      kept_user: picked.user,
      kept_volume: picked.volume,
      user_volume,
      stream_volume,
      set_volume,
      volumes_of,
   })
}

fn top_call(ix: &CodeMap<'_>, builder: &Func<'_>) -> Option<usize> {
   let code = decode(ix, builder.start, builder.end);
   let top = code
      .iter()
      .position(|insn| constant(ix, insn, Mnemonic::Movss) == Some(TOP))?;
   let next = code[top + 1..]
      .iter()
      .take(3)
      .find(|insn| insn.is_call_near() || insn.is_call_near_indirect())?;
   Some(next.ip() as usize)
}

struct Picked {
   to_volume: usize,
   keep:      usize,
   user:      usize,
   volume:    usize,
}

fn picked(
   ix: &CodeMap<'_>,
   to_volume: usize,
   set_volume: usize,
   known: [usize; 2],
) -> Found<Picked> {
   let found = ix
      .call_sites(to_volume)
      .into_iter()
      .filter_map(|site| {
         let func = ix.function(site)?;
         let sets = func
            .calls_at()
            .into_iter()
            .any(|(at, callee)| at > site && callee == set_volume);
         (!known.contains(&func.start) && sets).then_some((site, func))
      })
      .collect::<Vec<_>>();
   let (site, func) = match &found[..] {
      [one] => one,
      _ => return Err(format!("{} volume menu sliders", found.len())),
   };
   let code = decode(ix, *site, func.end);
   let set = code
      .iter()
      .position(|insn| insn.is_call_near() && insn.near_branch_target() == set_volume as u64)
      .ok_or("the volume menu slider sets no stream volume")?;
   let third = if win64(ix) {
      Register::R8
   } else {
      Register::RDX
   };
   let user = code[..set]
      .iter()
      .rev()
      .find(|insn| insn.mnemonic() == Mnemonic::Mov && insn.op0_register() == third)
      .filter(|insn| insn.op1_kind() == OpKind::Memory)
      .map(|insn| (insn.memory_base(), insn.memory_displacement64()))
      .ok_or("the volume menu slider names no user")?;
   let keeps = (0..code.len())
      .filter_map(|at| {
         let load = &code[at];
         if load.mnemonic() != Mnemonic::Mov
            || load.op1_kind() != OpKind::Memory
            || (load.memory_base(), load.memory_displacement64()) != user
            || load.op0_register() == third
         {
            return None;
         }
         let rest = &code[at + 1..];
         let call = rest.iter().position(|insn| insn.is_call_near())?;
         let stores = &rest[..call];
         let kept = stores.iter().find(|insn| {
            insn.mnemonic() == Mnemonic::Mov
               && insn.op0_kind() == OpKind::Memory
               && insn.op1_register() == load.op0_register()
         })?;
         let volume = stores.iter().find(|insn| {
            matches!(insn.mnemonic(), Mnemonic::Movss | Mnemonic::Movd)
               && insn.op0_kind() == OpKind::Memory
               && insn.memory_base() == kept.memory_base()
         })?;
         Some((rest[call].ip() as usize, kept, volume))
      })
      .collect::<Vec<_>>();
   let (keep, kept, volume) = match &keeps[..] {
      [one] => *one,
      _ => {
         return Err(format!(
            "the volume menu slider keeps {} user volumes",
            keeps.len()
         ));
      },
   };
   let change = change_at(&code, keep, win64(ix)).ok_or("the kept user volume is not passed on")?;
   let disp = |insn: &Instruction| {
      let start = if kept.memory_base() == change.0 {
         change.1
      } else {
         0
      };
      usize::try_from(insn.memory_displacement64().wrapping_sub(start))
         .ok()
         .filter(|&at| at < 0x40)
   };
   Ok(Picked {
      to_volume: *site,
      keep,
      user: disp(kept).ok_or("the kept user is outside of the change")?,
      volume: disp(volume).ok_or("the kept volume is outside of the change")?,
   })
}

fn win64(ix: &CodeMap<'_>) -> bool {
   matches!(ix.isa, Isa::X86_64 { win64: true })
}

fn change_at(code: &[Instruction], keep: usize, win64: bool) -> Option<(Register, u64)> {
   let call = code.iter().position(|insn| insn.ip() as usize == keep)?;
   let before = &code[..call];
   let passed = if win64 {
      before
         .iter()
         .rev()
         .take(12)
         .find(|insn| {
            insn.mnemonic() == Mnemonic::Mov
               && insn.op0_kind() == OpKind::Memory
               && insn.memory_base() == Register::RSP
               && insn.memory_displacement64() == 0x20
         })?
         .op1_register()
   } else {
      Register::R8
   };
   before
      .iter()
      .rev()
      .take(24)
      .find(|insn| insn.mnemonic() == Mnemonic::Lea && insn.op0_register() == passed)
      .filter(|_| passed != Register::None)
      .map(|insn| (insn.memory_base(), insn.memory_displacement64()))
}

fn reader(ix: &CodeMap<'_>, wrapper: usize) -> Option<usize> {
   const MOST: usize = 0x80;
   let func = ix.function(wrapper)?;
   func.calls().into_iter().find_map(|inner| {
      let hop = decode(ix, inner, inner + 0x20);
      let jump = hop
         .iter()
         .take(5)
         .find(|insn| insn.mnemonic() == Mnemonic::Jmp)?;
      let target = if jump.is_ip_rel_memory_operand() {
         ix.image
            .read_usize(usize::try_from(jump.ip_rel_memory_address()).ok()?)?
      } else {
         usize::try_from(jump.near_branch_target()).ok()?
      };
      let getter = decode(ix, target, target + MOST);
      let end = getter
         .iter()
         .position(|insn| insn.mnemonic() == Mnemonic::Ret)?;
      let code = &getter[..end];
      let reads = code.iter().any(|insn| {
         insn.mnemonic() == Mnemonic::Movss
            && insn.op1_kind() == OpKind::Memory
            && insn.memory_base() == Register::RAX
            && insn.memory_index() == Register::None
            && (8..=ENTRY_FIELD).contains(&insn.memory_displacement64())
      });
      let unset = code
         .iter()
         .any(|insn| constant(ix, insn, Mnemonic::Movss).is_some());
      (reads && unset).then_some(target)
   })
}

fn one(sites: &[usize], what: &str) -> Found<usize> {
   match sites {
      [one] => Ok(*one),
      _ => Err(format!("{} volume {what}", sites.len())),
   }
}

fn is_to_volume(ix: &CodeMap<'_>, callee: usize) -> bool {
   const MOST: usize = 0x40;
   let Some(func) = ix.function(callee) else {
      return false;
   };
   if has_constant(ix, &func, Mnemonic::Movsd, CURVE) {
      return true;
   }
   func.size() <= MOST
      && func
         .calls()
         .into_iter()
         .filter_map(|inner| ix.function(inner))
         .any(|inner| has_constant(ix, &inner, Mnemonic::Movsd, CURVE))
}

fn has_constant(ix: &CodeMap<'_>, func: &Func<'_>, mnemonic: Mnemonic, value: f64) -> bool {
   decode(ix, func.start, func.end)
      .iter()
      .any(|insn| constant(ix, insn, mnemonic) == Some(value))
}

fn decode(ix: &CodeMap<'_>, start: usize, end: usize) -> Vec<Instruction> {
   let Some(code) = end
      .checked_sub(start)
      .and_then(|len| ix.image.read(start, len))
   else {
      return Vec::new();
   };
   Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
      .into_iter()
      .collect()
}

fn constant(ix: &CodeMap<'_>, insn: &Instruction, mnemonic: Mnemonic) -> Option<f64> {
   if insn.mnemonic() != mnemonic || !insn.is_ip_rel_memory_operand() {
      return None;
   }
   let at = usize::try_from(insn.ip_rel_memory_address()).ok()?;
   match mnemonic {
      Mnemonic::Minss | Mnemonic::Divss | Mnemonic::Mulss | Mnemonic::Movss => {
         let bytes = ix.image.read(at, 4)?.try_into().ok()?;
         Some(f64::from(f32::from_le_bytes(bytes)))
      },
      _ => {
         let bytes = ix.image.read(at, 8)?.try_into().ok()?;
         Some(f64::from_le_bytes(bytes))
      },
   }
}
