use phoenix_hook::image::WORD;

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Op,
      flow::{
         Val,
         walk,
      },
   },
   locate::{
      arguments_on_stack,
      join_calls,
   },
   one,
};

const WORKSPACE: &[u8] = b"discord_desktop_workspace::workspace::Workspace";
const VIEW_ARG: usize = 2;
const VIDEO_ARG: usize = 3;
const ASK_ARG: usize = 3;
const REQUEST_ARGS: usize = 5;
const QUIET_CALLS: usize = 2;
const VTABLE_HEAD: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VoiceRequest {
   pub request: usize,
   pub session: usize,
}

pub fn voice_request(ix: &CodeMap<'_>) -> Found<VoiceRequest> {
   let found = join_calls::join_calls(ix)?;
   if found.channel_arg != 1 {
      return Err(format!(
         "the join takes its channel as argument {}",
         found.channel_arg
      ));
   }
   let join = ix.func(one("voice join", &found.joins)?)?;
   let named = ix.literal(WORKSPACE);
   let session = join
      .calls()
      .into_iter()
      .find(|callee| named.iter().any(|func| func.start == *callee))
      .ok_or_else(|| format!("{join:?} never asks the workspace for its session"))?;
   let quiet = join
      .callers()
      .iter()
      .filter(|caller| {
         caller.calls().len() == QUIET_CALLS
            && passes(ix, caller, join.start, [(VIEW_ARG, 0), (VIDEO_ARG, 0)])
      })
      .copied()
      .collect::<Vec<_>>();
   let quiet = one("joining a call without a sound", &quiet)?;
   let word = WORD;
   let table = ix
      .image
      .words_leading_to(quiet.start)
      .into_iter()
      .min()
      .and_then(|first| first.checked_sub(VTABLE_HEAD * word))
      .ok_or_else(|| format!("{quiet:?} is in no closure table"))?;
   let request = ix.loaders(table..table + 1).one("asking to join a call")?;
   if let Some(arity) = arguments_on_stack(ix, &request)
      && arity != REQUEST_ARGS
   {
      return Err(format!(
         "{request:?} takes {arity} arguments, expected {REQUEST_ARGS}"
      ));
   }
   if !request.calls().contains(&session) {
      return Err(format!(
         "{request:?} never asks the workspace for its session"
      ));
   }
   if !request
      .callers()
      .iter()
      .any(|caller| passes(ix, caller, request.start, [(ASK_ARG, 1)]))
   {
      return Err(format!(
         "no caller of {request:?} asks before a channel change"
      ));
   }
   Ok(VoiceRequest {
      request: request.start,
      session,
   })
}

fn passes<const N: usize>(
   ix: &CodeMap<'_>,
   caller: &Func<'_>,
   callee: usize,
   wanted: [(usize, u64); N],
) -> bool {
   let mut matched = false;
   walk(ix.isa, &caller.plain_steps(), |_, step, regs| {
      if step.op == Op::Call(callee) {
         matched |= wanted.iter().all(|&(arg, value)| {
            ix.isa
               .arg(arg)
               .is_some_and(|reg| regs[usize::from(reg)] == Val::Imm(value))
         });
      }
   });
   matched
}
