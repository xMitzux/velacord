use std::collections::BTreeMap;

use super::{
   PIECES_BODY,
   PIECES_HEADERS,
   PIECES_RESULT_SIZE,
   RequestOptions,
   ShapeOfResponse,
   TransportForHttp,
   allocator::{
      callees,
      small,
   },
   response::Followed,
};
use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Line,
      Op,
      Reg,
      flow::{
         self,
         Val,
      },
   },
   locate::tokio::{
      ContextOfTokio,
      context_of_tokio,
   },
   pick::Pick,
};

pub const ERROR_PLACE: usize = 8;
pub const ERROR_KIND: usize = 24;

const GLUE: usize = 0x100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RequestsByPlugins {
   pub context:       ContextOfTokio,
   pub extras:        RequestOptions,
   pub drop_response: usize,
   pub transport:     usize,
}

pub fn requests_by_plugins(ix: &CodeMap<'_>, http: &TransportForHttp) -> Found<RequestsByPlugins> {
   if http.response.clone()? == ShapeOfResponse::Buffered {
      return Err("a buffered response has no drop glue to locate".to_owned());
   }
   let context = context_of_tokio(ix).or_else(|wrapped| {
      let inlined = inlined_tokio_context(ix);
      inlined.map_err(|inlined| format!("{wrapped}; {inlined}"))
   })?;
   let requests = RequestsByPlugins {
      context,
      extras: RequestOptions::of(http.request)?,
      drop_response: lets_response_go(ix)?,
      transport: arc_of_transport(ix, http)?,
   };
   error_of_transport(ix)?;
   Ok(requests)
}

fn inlined_tokio_context(ix: &CodeMap<'_>) -> Found<ContextOfTokio> {
   const WITHOUT_RUNTIME: u64 = 2;
   let isa = ix.isa;
   let handle = isa.takes_after_slot(0)?;
   let setter = ix
      .literal(b"reached max `enter` depth")
      .one("tokio's set_current")?;
   let hands_on = |func: &Func<'_>| {
      let body = Body::given(ix, func.plain_steps(), &[(handle, 0)]);
      let mut calls = body.calls();
      calls.any(|(line, callee)| callee == setter.start && line.after_slot(1).given() == Some(0))
   };
   let enters = setter
      .plain_callers()
      .filter(|func| func.size() <= GLUE && hands_on(func))
      .one("try_set_current")?;
   let reads_handle = |func: &Func<'_>| {
      let body = Body::given(ix, func.plain_steps(), &[(isa.sret(), 0)]);
      let stores = |at: isize, size: u8, wanted: u64| {
         body.lines().any(|line| {
            line.op().store().is_some_and(|(value, place)| {
               place.size == size
                  && line.in_given(place) == Some(at)
                  && line.number(value) == Some(wanted)
            })
         })
      };
      stores(0, 8, WITHOUT_RUNTIME) && stores(8, 1, 0) && stores(8, 1, 1)
   };
   let destructors = enters.loads().filter(|&address| {
      let behind = ix.image.one_word_from(address);
      let is_function = |at: usize| ix.image.is_function(at);
      is_function(address) || behind.is_some_and(is_function)
   });
   let users = ix.funcs(destructors.flat_map(|address| ix.uses(address)));
   let readers =
      users.filter(|func| func.start != enters.start && func.size() <= GLUE && reads_handle(func));
   Ok(ContextOfTokio {
      try_current:     readers.one("tokio handle reader")?.start,
      try_set_current: enters.start,
   })
}

const ERROR: isize = ERROR_PLACE.cast_signed();

fn marks_kind(line: Line<'_>) -> bool {
   let stored = line.op().store().filter(|(_, place)| place.size == 1);
   let at = stored.and_then(|(_, place)| line.in_given(place));
   at == Some(ERROR + ERROR_KIND.cast_signed())
}

fn builds_kind(ix: &CodeMap<'_>, builder: &Func<'_>, into: Reg, tails: usize) -> bool {
   let body = Body::given(ix, builder.plain_steps(), &[(into, ERROR)]);
   let tail = body.lines().find_map(|line| {
      match line.op() {
         Op::Jump(tail) if !builder.holds(tail) && line.reg(into).given() == Some(ERROR) => {
            ix.func(tail).ok()
         },
         _ => None,
      }
   });
   body.lines().any(marks_kind)
      || tail.is_some_and(|tail| tails > 0 && builds_kind(ix, &tail, into, tails - 1))
}

pub fn error_of_transport(ix: &CodeMap<'_>) -> Found<usize> {
   const STALLED: &[u8] = b"the response stalled past its idle timeout";
   const ARGS: Reg = 16;
   let len = Val::Imm(STALLED.len() as u64);
   let builds_error = |poll_next: &Func<'_>| {
      let body = Body::given(ix, poll_next.plain_steps(), &[(ix.isa.sret(), 0)]);
      let mut calls = body.calls();
      calls.any(|(line, builder)| {
         let has =
            |wanted: &dyn Fn(Val) -> bool| (0..ARGS).rev().find(|&reg| wanted(line.reg(reg)));
         let text = has(&|value| value == len).is_some()
            && has(&|value| matches!(value, Val::Addr(_))).is_some();
         let into = has(&|value| value.given() == Some(ERROR));
         into.filter(|_| text).is_some_and(|into| {
            body.after(line.at).any(marks_kind)
               || small(ix, builder, GLUE).is_some_and(|builder| builds_kind(ix, &builder, into, 1))
         })
      })
   };
   let polls = ix.literal(STALLED).filter(builds_error);
   Ok(polls
      .one("a body making the known error when it stalls")?
      .start)
}

pub fn arc_of_transport(ix: &CodeMap<'_>, http: &TransportForHttp) -> Found<usize> {
   const HELPER: usize = 0x200;
   const SEND: usize = 24;
   let allocates = |func: &Func<'_>, size: Val| {
      let body = func.flat_body();
      let mut calls = body.lines().filter(|line| flow::calls(line.step));
      calls.any(|line| line.arg(0) == size || line.arg(1) == size)
   };
   let in_arc = |at: usize, inner: usize| {
      let inner = Val::Imm(inner as u64);
      let users = ix.funcs(ix.uses(at));
      users.iter().any(|user| {
         let mut helpers = callees(ix, user)
            .into_iter()
            .filter_map(|callee| small(ix, callee, HELPER));
         allocates(user, inner) || helpers.any(|helper| allocates(&helper, inner))
      })
   };
   let built = http.send.slots.iter().filter_map(|slot| {
      let at = slot - SEND;
      let vtable = ix.vtable(at)?;
      let inner = bytes_in_arc(vtable.size, vtable.align)?;
      in_arc(at, inner).then_some((at, vtable))
   });
   let built = built.collect::<Vec<_>>();
   let layouts = built.iter().map(|(_, vtable)| (vtable.size, vtable.align));
   layouts.alike("layout of the transports built in an Arc")?;
   let vtables = built.into_iter().map(|(at, _)| at);
   vtables
      .min()
      .ok_or_else(|| "the transport isn't inside an Arc".to_owned())
}

#[must_use]
pub fn bytes_in_arc(size: usize, align: usize) -> Option<usize> {
   const COUNTS: usize = 16;
   const COUNT_ALIGN: usize = 8;
   if !align.is_power_of_two() {
      return None;
   }
   let end = COUNTS.checked_next_multiple_of(align)?.checked_add(size)?;
   end.checked_next_multiple_of(align.max(COUNT_ALIGN))
}

pub fn lets_response_go(ix: &CodeMap<'_>) -> Found<usize> {
   const SOURCE: &str = "net-seam/src/response.rs";
   let panicking = ix.source(SOURCE);
   let bodies = panicking.iter().flat_map(Func::calls).settled();
   let mut drops = Vec::new();
   for body in bodies {
      for glue in ix.funcs(ix.call_sites(body)).iter() {
         drops.extend(dropped_fields(ix, glue, body)?.map(|fields| (glue.start, fields)));
      }
   }
   let first = drops.iter().map(|(start, _)| *start).min();
   let first = first.ok_or("headers and body of a response are never dropped together")?;
   let fields = drops.into_iter().map(|(_, fields)| fields);
   fields.alike("field list of the response drops")?;
   Ok(first)
}

fn dropped_fields(ix: &CodeMap<'_>, glue: &Func<'_>, body: usize) -> Found<Option<Vec<usize>>> {
   const FEWEST: usize = 3;
   let this = ix.isa.takes(0)?;
   if glue.size() > GLUE {
      return Ok(None);
   }
   let response = Followed::new(ix, glue.plain_steps(), this);
   let mut drops = BTreeMap::new();
   for line in response.body.lines() {
      let target = line.op().goes_to().filter(|&target| !glue.holds(target));
      if let Some((target, at)) = target.zip(response.offset(line.reg(this))) {
         match usize::try_from(at) {
            Ok(at) if at < PIECES_RESULT_SIZE => drops.entry(at).or_insert(target),
            _ => return Ok(None),
         };
      }
   }
   let targets = drops.values().settled();
   let whole = drops.len() >= FEWEST
      && targets.len() == drops.len()
      && drops.keys().next() == Some(&PIECES_HEADERS)
      && drops.get(&PIECES_BODY) == Some(&body);
   Ok(whole.then(|| drops.into_keys().collect()))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn an_arc_keeps_two_counts_in_front_of_its_value() {
      let sizes = [(192, 8), (20, 4), (40, 32), (8, 3)];
      let inner = sizes.map(|(size, align)| bytes_in_arc(size, align));
      assert_eq!(inner, [Some(208), Some(40), Some(96), None]);
   }
}
