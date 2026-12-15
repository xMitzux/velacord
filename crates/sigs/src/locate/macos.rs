use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      Index,
      Native,
      Op,
   },
   locate::CodePatch,
   one,
};

pub const RELAUNCH_SCRIPT: &[u8] =
   br#"while kill -0 "$0" 2>/dev/null; do sleep 0.2; done; /usr/bin/open -n "$1"; rm -rf "$2""#;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub enum Relaunch {
   Script(usize),
   Helper(usize),
}

pub fn relaunch(ix: &Index<'_>) -> Found<Relaunch> {
   if let Ok(script) = one("relaunch script", &ix.text(RELAUNCH_SCRIPT)) {
      return Ok(Relaunch::Script(script));
   }
   one(
      "relaunch helper",
      &ix.text(b"the relaunch helper only waits for the process that starts it"),
   )
   .map(Relaunch::Helper)
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum UnderFrame {
   Getter(usize),
   Reads(Vec<CodePatch>),
}

pub fn pages_under_frame(ix: &Index<'_>) -> Found<UnderFrame> {
   const LOOKBACK: usize = 8;

   let helper = ix
      .literal(b"webview: ordered under the window's frame")
      .one("webview under-frame helper")?;
   let mut found = Vec::new();
   let mut flags = Vec::new();
   for site in ix.call_sites(helper.start) {
      let Some(steps) = ix.function(site).map(|caller| caller.steps()) else {
         continue;
      };
      let Some(call) = steps
         .iter()
         .position(|step| step.at == site && step.op == Op::Call(helper.start))
      else {
         continue;
      };
      let before = &steps[call.saturating_sub(LOOKBACK)..call];
      flags.push(before.windows(2).rev().find_map(|pair| {
         let Op::Global {
            target,
            store: false,
         } = pair[0].op
         else {
            return None;
         };
         let (
            Native::Arm64(Insn::Load { rt, size: 1, .. }),
            Native::Arm64(Insn::Tbz {
               rt: tested,
               bit: 0,
               nonzero: false,
               ..
            }),
         ) = (pair[0].native, pair[1].native)
         else {
            return None;
         };
         (rt == tested).then_some(target)
      }));
      let gate = before
         .windows(2)
         .rev()
         .find_map(|pair| {
            let Op::Call(target) = pair[0].op else {
               return None;
            };
            let on_false = matches!(
               pair[1].native,
               Native::Arm64(
                  Insn::Tbz {
                     rt: 0,
                     bit: 0,
                     nonzero: false,
                     ..
                  } | Insn::Cbz {
                     rt: 0,
                     nonzero: false,
                     ..
                  }
               )
            );
            (on_false && ix.func(target).is_ok()).then_some(target)
         });
      found.extend(gate);
   }
   found.sort_unstable();
   found.dedup();
   if found.is_empty()
      && let [Some(flag), ..] = flags[..]
      && flags.iter().all(|&other| other == Some(flag))
   {
      return unset_reads(ix, flag).map(UnderFrame::Reads);
   }
   one("pages_under_frame", &found).map(UnderFrame::Getter)
}

fn unset_reads(ix: &Index<'_>, flag: usize) -> Found<Vec<CodePatch>> {
   const LDRB: (u32, u32) = (0xFFC0_0000, 0x3940_0000);
   const MOVZ: u32 = 0x5280_0000;

   ix.loads_of(flag..flag + 1)
      .into_iter()
      .map(|(site, _)| {
         let load = ix
            .image
            .read_u32(site)
            .filter(|word| word & LDRB.0 == LDRB.1)
            .ok_or_else(|| format!("{site:#x} takes the address of the under-frame flag"))?;
         CodePatch::at(ix, site, &(MOVZ | load & 0x1F).to_le_bytes())
      })
      .collect()
}
