use iced_x86::{
   Decoder,
   DecoderOptions,
   Instruction,
   Mnemonic,
   Register,
};

use crate::{
   Found,
   index::{
      Func,
      Index,
   },
};

const ITEM: &[u8] = b"user-volume";
const TOP: f64 = 200.0;
const CURVE: f64 = 2.8;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct VoiceVolume {
   pub menu_to_slider:    usize,
   pub drawn_to_slider:   usize,
   pub keys_to_slider:    usize,
   pub keys_to_volume:    usize,
   pub dragged_to_volume: usize,
   pub user_volume:       usize,
   pub stream_volume:     usize,
   pub set_volume:        usize,
   pub volumes_of:        usize,
}

pub fn sites(ix: &Index<'_>) -> Found<VoiceVolume> {
   let found = ix
      .literal(ITEM)
      .iter()
      .flat_map(|menu| menu.calls_at())
      .filter(|&(_, callee)| ix.function(callee).is_some_and(|func| has_constant(ix, &func, Mnemonic::Minsd, TOP)))
      .collect::<Vec<_>>();
   let (menu_to_slider, to_slider) = match found[..] {
      [one] => one,
      _ => return Err(format!("the user volume items call {} volume-to-slider functions", found.len())),
   };

   let mut drawn = Vec::new();
   let mut keys = Vec::new();
   for site in ix.call_sites(to_slider) {
      let after = decode(ix, site, site + 0x60);
      let after = after.get(1..).unwrap_or_default();
      if after.iter().take(16).any(|insn| constant(ix, insn, Mnemonic::Divss) == Some(TOP)) {
         drawn.push(site);
      }
      if after.iter().take(8).any(|insn| constant(ix, insn, Mnemonic::Minss) == Some(TOP)) {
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
   let volumes_of = ix
      .function(set_volume)
      .and_then(|func| func.calls_at().first().map(|&(_, callee)| callee))
      .ok_or("the volume setter has no store")?;

   Ok(VoiceVolume {
      menu_to_slider,
      drawn_to_slider,
      keys_to_slider,
      keys_to_volume,
      dragged_to_volume,
      user_volume,
      stream_volume,
      set_volume,
      volumes_of,
   })
}

fn reader(ix: &Index<'_>, wrapper: usize) -> Option<usize> {
   const MOST: usize = 0x40;
   let func = ix.function(wrapper)?;
   func.calls().into_iter().find_map(|inner| {
      let hop = decode(ix, inner, inner + 0x10);
      let target = hop
         .iter()
         .take(3)
         .find(|insn| insn.mnemonic() == Mnemonic::Jmp && insn.is_jmp_short_or_near())?
         .near_branch_target();
      let target = usize::try_from(target).ok()?;
      let getter = decode(ix, target, target + MOST);
      let end = getter.iter().position(|insn| insn.mnemonic() == Mnemonic::Ret)?;
      let code = &getter[..end];
      let reads = code.iter().any(|insn| {
         insn.mnemonic() == Mnemonic::Movss
            && insn.memory_base() == Register::RAX
            && insn.memory_displacement64() == 8
      });
      let unset = code.iter().any(|insn| constant(ix, insn, Mnemonic::Movss).is_some());
      (reads && unset).then_some(target)
   })
}

fn one(sites: &[usize], what: &str) -> Found<usize> {
   match sites {
      [one] => Ok(*one),
      _ => Err(format!("{} volume {what}", sites.len())),
   }
}

fn is_to_volume(ix: &Index<'_>, callee: usize) -> bool {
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

fn has_constant(ix: &Index<'_>, func: &Func<'_>, mnemonic: Mnemonic, value: f64) -> bool {
   decode(ix, func.start, func.end)
      .iter()
      .any(|insn| constant(ix, insn, mnemonic) == Some(value))
}

fn decode(ix: &Index<'_>, start: usize, end: usize) -> Vec<Instruction> {
   let Some(code) = end.checked_sub(start).and_then(|len| ix.image.read(start, len)) else {
      return Vec::new();
   };
   Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
      .into_iter()
      .collect()
}

fn constant(ix: &Index<'_>, insn: &Instruction, mnemonic: Mnemonic) -> Option<f64> {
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
