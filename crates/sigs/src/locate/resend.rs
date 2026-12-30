use std::ops::Range;

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Op,
      Place,
      Step,
      flow,
   },
   pick::Pick,
};

const FIELDS: Range<isize> = 0x100..0x10_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Resend {
   pub voice:          usize,
   pub state_in_voice: usize,
   pub voice_handle:   usize,
   pub presence:       usize,
   pub presence_drop:  usize,
}

pub fn resend(ix: &CodeMap<'_>) -> Found<Resend> {
   const LARGEST_WRAPPER: usize = 0x400;
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Err("state resends are only located in x86-64 builds".to_owned());
   }
   let send = ix.literal(b"op 3 presence update");
   let send = send.one("sending a command to the gateway")?;
   let [voice, state_in_voice, voice_handle] = voice(ix, &send)?;
   let wrapper = ix
      .literal(b"presence failed")
      .one("presence sync wrapper")?;
   if wrapper.size() > LARGEST_WRAPPER {
      return Err(format!(
         "presence sync wrapper at {:#x} is {} bytes",
         wrapper.start,
         wrapper.size()
      ));
   }
   let syncs = wrapper.callees();
   let syncs = syncs.filter(|func| func.calls().contains(&send.start));
   let presence = syncs.one("presence sync")?.start;
   let mut known = send.calls();
   known.extend([presence, send.start]);
   let others = wrapper.calls().into_iter();
   let drops = others.filter(|callee| !known.contains(callee));
   Ok(Resend {
      voice,
      state_in_voice,
      voice_handle,
      presence,
      presence_drop: drops.agreed("presence result drop")?,
   })
}

fn voice(ix: &CodeMap<'_>, send: &Func<'_>) -> Found<[usize; 3]> {
   const LARGEST: usize = 0x300;
   const SKIPPED: &[u8] =
      b"voice: another account took the voice slot during the join; not sending it";
   let join = ix.literal(SKIPPED).one("sending that you join a call")?;
   let joined = join.callees();
   if !joined.starts_with(send.start) {
      return Err("the voice join does not send a gateway command".to_owned());
   }
   let shares_helper = |func: &Func<'_>| {
      let mut both = [func.start, join.start];
      both.sort_unstable();
      let shared = func.callees().and(&joined);
      let mut helpers = shared.iter().filter(|helper| helper.start != send.start);
      helpers.any(|helper| helper.callers().starts() == both)
   };
   let resends = send
      .callers()
      .filter(|func| func.start != join.start && func.size() <= LARGEST && shares_helper(func));
   resends
      .iter()
      .decoded("sending your voice state once more", |func| {
         Ok([func.start, state_offset(func)?, handle_arg(ix, func)?])
      })
}

fn handle_arg(ix: &CodeMap<'_>, func: &Func<'_>) -> Found<usize> {
   const HANDLE_ARGS: usize = 2;
   let steps = func.steps();
   let mut written = 0_u32;
   let copied = steps.iter().map_while(|step| {
      let fresh = step.op.moves().filter(|&(_, src)| written >> src & 1 == 0);
      written |= step.writes;
      (!flow::calls(step)).then(|| ix.isa.position(fresh?.1))
   });
   let args = copied.flatten().filter(|&arg| arg < HANDLE_ARGS);
   args.agreed("voice state resend handle")
}

fn state_offset(func: &Func<'_>) -> Found<usize> {
   let steps = func.steps();
   let offsets = steps.iter().filter_map(|step| step.op.offset());
   let (moved, derived) = offsets.partition::<Vec<_>, _>(|(reg, from)| *reg == from.base);
   let follows_lock = |state: isize| {
      let lock = state - 8;
      FIELDS.contains(&state) && derived.iter().any(|(_, from)| from.disp == lock)
   };
   let moved = moved.into_iter().map(|(_, from)| from);
   let states = moved.filter(|from| follows_lock(from.disp));
   let mut states = states.filter_map(Place::field).settled();
   if states.is_empty() {
      states = locked_states(&steps);
   }
   states.into_iter().single("a field of the voice state")
}

fn locked_states(steps: &[Step]) -> Vec<usize> {
   let touched = steps.iter().filter_map(|step| {
      let read = step.op.offset().or_else(|| step.op.loads_word());
      read.map(|(_, place)| place)
   });
   let touched = touched.collect::<Vec<_>>();
   let states = steps.iter().filter_map(|step| {
      let Op::Atomic { base, disp, .. } = step.op else {
         return None;
      };
      let state = Place::word(base, disp + 8);
      let is_state = FIELDS.contains(&disp) && touched.contains(&state);
      state.field().filter(|_| is_state)
   });
   states.settled()
}
