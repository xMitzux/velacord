use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      Index,
      Native,
      Op,
   },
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

pub fn pages_under_frame(ix: &Index<'_>) -> Found<usize> {
   const LOOKBACK: usize = 8;

   let helper = ix
      .literal(b"webview: ordered under the window's frame")
      .one("webview under-frame helper")?;
   let mut found = Vec::new();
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
      let gate = steps[call.saturating_sub(LOOKBACK)..call]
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
   one("pages_under_frame", &found)
}
