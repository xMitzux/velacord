use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      CodeMap,
      Native,
      Op,
      Step,
   },
   locate::PatchOfCode,
   pick::Pick,
};

pub const SCRIPT_TO_COME_BACK: &[u8] =
   br#"while kill -0 "$0" 2>/dev/null; do sleep 0.2; done; /usr/bin/open -n "$1"; rm -rf "$2""#;

const RELAUNCH_HELPER: &[u8] = b"the relaunch helper only waits for the process that starts it";

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub enum RestartWay {
   Script(usize),
   Helper(usize),
}

pub fn relaunch(ix: &CodeMap<'_>) -> Found<RestartWay> {
   let only = |text: &[u8]| {
      ix.text(text)
         .into_iter()
         .single("relaunch script or helper")
   };
   only(SCRIPT_TO_COME_BACK)
      .map(RestartWay::Script)
      .or_else(|_| only(RELAUNCH_HELPER).map(RestartWay::Helper))
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum UnderFrame {
   Getter(usize),
   Reads(Vec<PatchOfCode>),
}

pub fn shows_pages_below(ix: &CodeMap<'_>) -> Found<UnderFrame> {
   let helper = ix
      .literal(b"webview: ordered under the window's frame")
      .one("webview helper that logs the frame order")?;
   let guards = ix
      .call_sites(helper.start)
      .into_iter()
      .filter_map(|site| steps_before(ix, site))
      .collect::<Vec<_>>();
   let getters = guards
      .iter()
      .filter_map(|steps| asked_getter(ix, steps))
      .settled();
   if getters.is_empty()
      && let [Some(flag)] = guards.iter().map(|steps| tested_flag(steps)).settled()[..]
   {
      return reads_as_unset(ix, flag).map(UnderFrame::Reads);
   }
   getters
      .into_iter()
      .single("pages_under_frame")
      .map(UnderFrame::Getter)
}

fn steps_before(ix: &CodeMap<'_>, site: usize) -> Option<Vec<Step>> {
   const REACH: usize = 8;
   let mut steps = ix.function(site)?.steps();
   let call = steps
      .iter()
      .position(|step| step.at == site && step.op.callee().is_some())?;
   steps.truncate(call);
   Some(steps.split_off(call.saturating_sub(REACH)))
}

fn asked_getter(ix: &CodeMap<'_>, steps: &[Step]) -> Option<usize> {
   steps
      .windows(2)
      .rev()
      .filter(|pair| pair[1].skips_on_zero(0))
      .filter_map(|pair| pair[0].op.callee())
      .find(|&getter| ix.func(getter).is_ok())
}

fn tested_flag(steps: &[Step]) -> Option<usize> {
   steps.windows(2).rev().find_map(|pair| {
      match (pair[0].op, pair[0].native) {
         (
            Op::Global {
               target,
               store: false,
            },
            Native::Arm64(Insn::Load { rt, size: 1, .. }),
         ) => pair[1].skips_on_zero(rt).then_some(target),
         _ => None,
      }
   })
}

fn reads_as_unset(ix: &CodeMap<'_>, flag: usize) -> Found<Vec<PatchOfCode>> {
   const LDRB_MASK: u32 = 0xFFC0_0000;
   const LDRB: u32 = 0x3940_0000;
   const MOV_ZERO: u32 = 0x5280_0000;
   let unset = |site: usize| {
      match ix.image.read_u32(site) {
         Some(word) if word & LDRB_MASK == LDRB => {
            PatchOfCode::at(ix, site, &(MOV_ZERO | word & 0x1F).to_le_bytes())
         },
         _ => Err(format!("{site:#x} uses the frame flag without a byte load")),
      }
   };
   ix.uses(flag).map(unset).collect()
}
