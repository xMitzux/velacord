use std::collections::BTreeSet;

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Op,
      flow,
   },
};

const GATEWAY_SEND: &[u8] = b"op 3 presence update";
const JOIN_SKIPPED: &[u8] =
   b"voice: another account took the voice slot during the join; not sending it";
const PRESENCE_FAILED: &[u8] = b"presence failed";
const MOST_VOICE: usize = 0x300;
const MOST_PRESENCE: usize = 0x400;
const LEAST_STATE: isize = 0x100;
const MOST_STATE: isize = 0x10_0000;
const HANDLE_ARGS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Resend {
   pub voice:         usize,
   pub voice_state:   usize,
   pub voice_handle:  usize,
   pub presence:      usize,
   pub presence_drop: usize,
}

pub fn resend(ix: &CodeMap<'_>) -> Found<Resend> {
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Err("state resends are only located in x86-64 builds".to_owned());
   }
   let send = ix.literal(GATEWAY_SEND).one("gateway command send")?;
   let (voice, voice_state, voice_handle) = voice(ix, &send)?;
   let (presence, presence_drop) = presence(ix, &send)?;
   Ok(Resend {
      voice,
      voice_state,
      voice_handle,
      presence,
      presence_drop,
   })
}

fn voice(ix: &CodeMap<'_>, send: &Func<'_>) -> Found<(usize, usize, usize)> {
   let join = ix.literal(JOIN_SKIPPED).one("voice join send")?;
   if !join.calls().contains(&send.start) {
      return Err("the voice join does not send a gateway command".to_owned());
   }
   let joined = join.calls().into_iter().collect::<BTreeSet<_>>();
   let found = send
      .callers()
      .iter()
      .filter(|func| func.start != join.start && func.size() <= MOST_VOICE)
      .filter(|func| {
         func
            .calls()
            .into_iter()
            .filter(|&callee| callee != send.start && joined.contains(&callee))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .any(|callee| only_called_by(ix, callee, &[func.start, join.start]))
      })
      .map(|func| func.start)
      .collect::<BTreeSet<_>>()
      .into_iter()
      .collect::<Vec<_>>();
   let mut missed = None;
   let mut resends = Vec::new();
   for start in found {
      let checked = ix
         .func(start)
         .and_then(|func| Ok((start, state_offset(&func)?, handle_arg(ix, &func)?)));
      match checked {
         Ok(resend) => resends.push(resend),
         Err(err) => drop(missed.get_or_insert(err)),
      }
   }
   match resends[..] {
      [one] => Ok(one),
      [] => Err(missed.unwrap_or_else(|| "voice state resend matched 0 times".to_owned())),
      _ => {
         Err(format!(
            "voice state resend matched {} times",
            resends.len()
         ))
      },
   }
}

fn handle_arg(ix: &CodeMap<'_>, func: &Func<'_>) -> Found<usize> {
   let mut written = 0_u32;
   let mut read = BTreeSet::new();
   for step in func.steps() {
      if flow::calls(&step) {
         break;
      }
      if let Op::Move { src, .. } = step.op
         && written & (1 << src) == 0
         && let Some(arg) = (0..HANDLE_ARGS).find(|&arg| ix.isa.arg(arg) == Some(src))
      {
         read.insert(arg);
      }
      written |= step.writes;
   }
   crate::one(
      "voice state resend handle",
      &read.into_iter().collect::<Vec<_>>(),
   )
}

fn locked_states(func: &Func<'_>) -> BTreeSet<isize> {
   let steps = func.steps();
   let touched = steps
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Load {
               base,
               disp,
               size: 8,
               ..
            }
            | Op::Offset { base, disp, .. } => Some((base, disp)),
            _ => None,
         }
      })
      .collect::<BTreeSet<_>>();
   steps
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Atomic { base, disp, .. } => Some((base, disp)),
            _ => None,
         }
      })
      .filter(|&(base, lock)| {
         (LEAST_STATE..MOST_STATE).contains(&lock) && touched.contains(&(base, lock + 8))
      })
      .map(|(_, lock)| lock + 8)
      .collect()
}

fn only_called_by(ix: &CodeMap<'_>, callee: usize, wanted: &[usize]) -> bool {
   let Ok(func) = ix.func(callee) else {
      return false;
   };
   let callers = func
      .callers()
      .iter()
      .map(|caller| caller.start)
      .collect::<BTreeSet<_>>();
   callers.len() == wanted.len() && wanted.iter().all(|start| callers.contains(start))
}

fn state_offset(func: &Func<'_>) -> Found<usize> {
   let steps = func.steps();
   let locks = steps
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Offset { reg, base, disp } if reg != base => Some(disp),
            _ => None,
         }
      })
      .collect::<BTreeSet<_>>();
   let states = steps
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Offset { reg, base, disp }
               if reg == base
                  && (LEAST_STATE..MOST_STATE).contains(&disp)
                  && locks.contains(&(disp - 8)) =>
            {
               usize::try_from(disp).ok()
            },
            _ => None,
         }
      })
      .collect::<BTreeSet<_>>()
      .into_iter()
      .collect::<Vec<_>>();
   if states.is_empty() {
      let locked = locked_states(func)
         .into_iter()
         .filter_map(|state| usize::try_from(state).ok())
         .collect::<Vec<_>>();
      return crate::one("voice state field", &locked);
   }
   crate::one("voice state field", &states)
}

fn presence(ix: &CodeMap<'_>, send: &Func<'_>) -> Found<(usize, usize)> {
   let wrapper = ix.literal(PRESENCE_FAILED).one("presence sync wrapper")?;
   if wrapper.size() > MOST_PRESENCE {
      return Err(format!(
         "presence sync wrapper at {:#x} is {} bytes",
         wrapper.start,
         wrapper.size()
      ));
   }
   let syncs = wrapper
      .calls()
      .into_iter()
      .collect::<BTreeSet<_>>()
      .into_iter()
      .filter(|&callee| {
         ix.func(callee)
            .is_ok_and(|func| func.calls().contains(&send.start))
      })
      .collect::<Vec<_>>();
   let sync = crate::one("presence sync", &syncs)?;
   let logging = send.calls().into_iter().collect::<BTreeSet<_>>();
   let drops = wrapper
      .calls()
      .into_iter()
      .filter(|&callee| callee != sync && callee != send.start && !logging.contains(&callee))
      .collect::<BTreeSet<_>>()
      .into_iter()
      .collect::<Vec<_>>();
   Ok((sync, crate::one("presence result drop", &drops)?))
}
