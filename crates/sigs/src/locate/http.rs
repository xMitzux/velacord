use std::ops::RangeInclusive;

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
   },
   pick::Pick,
};

mod allocator;
mod plugin;
mod request;
mod response;

pub(crate) use self::allocator::frees;
pub use self::{
   allocator::allocator_of_discord,
   plugin::{
      ERROR_KIND,
      ERROR_PLACE,
      RequestsByPlugins,
      arc_of_transport,
      bytes_in_arc,
      error_of_transport,
      lets_response_go,
      requests_by_plugins,
   },
};

pub const HEADERS_SIZE: usize = 0x60;
pub const BODY_BYTES: usize = 0x38;
pub const STRING_BYTES: usize = 0x18;
pub const WHOLE_RESULT_SIZE: usize = 0x80;
pub const PIECES_RESULT_SIZE: usize = 0x1C8;
pub const PIECES_BODY: usize = 0x178;
pub const PIECES_HEADERS: usize = PIECES_BODY - HEADERS_SIZE;

const METHOD: usize = 24;
const FUTURE: RangeInclusive<usize> = 0x100..=0x4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ShapeOfRequest {
   pub bytes:  usize,
   pub body:   BodyLayout,
   pub url:    usize,
   pub method: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BodyLayout {
   pub at:    usize,
   pub empty: u64,
}

impl BodyLayout {
   #[must_use]
   pub const fn filled(self) -> u64 {
      self.empty + 1
   }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RequestOptions {
   pub redirect:  usize,
   pub limits_at: usize,
   pub flags:     usize,
   pub label:     usize,
   pub route:     usize,
   pub ids:       usize,
}

impl RequestOptions {
   pub fn of(request: ShapeOfRequest) -> Found<Self> {
      const REDIRECT: usize = 0x18;
      const TIMEOUTS: usize = 0x30;
      const IDS: usize = 0x18;
      const ROUTE: usize = 0x10;
      const LABEL: usize = 0x28;
      const FLAGS: usize = 8;
      let mut end = 0;
      let mut take = |size: usize| {
         let at = end;
         end += size;
         at
      };
      take(HEADERS_SIZE);
      let redirect = take(REDIRECT);
      let body = take(BODY_BYTES);
      let url = take(STRING_BYTES);
      let limits_at = take(TIMEOUTS);
      let method = take(STRING_BYTES);
      let [ids, route, label, flags] = [IDS, ROUTE, LABEL, FLAGS].map(take);
      let known = ShapeOfRequest {
         bytes: end,
         body: BodyLayout {
            at: body,
            ..request.body
         },
         url,
         method,
      };
      if request != known {
         return Err(format!("{request:x?} is not the known {known:x?}"));
      }
      Ok(Self {
         redirect,
         limits_at,
         ids,
         route,
         label,
         flags,
      })
   }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ShapeOfResponse {
   Buffered,
   Streamed { status: usize },
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TransportForHttp {
   pub send:     VtableMethod,
   pub request:  ShapeOfRequest,
   pub poll:     VtableMethod,
   pub response: Found<ShapeOfResponse>,
   pub heap:     HostHeap,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct VtableMethod {
   pub func:  usize,
   pub slots: Vec<usize>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HostHeap {
   pub alloc: Option<usize>,
   pub free:  Option<usize>,
}

pub fn transport_for_http(ix: &CodeMap<'_>) -> Found<TransportForHttp> {
   const TRANSPORT: RangeInclusive<usize> = 1..=0x2000;
   let users = ix.text_users(b"a host file body needs the host's transport");
   let sends = users.iter().map(|func| {
      let slots = slots_in_vtable(ix, func.start, TRANSPORT);
      (func, slots)
   });
   let (send, send_slots) = sends
      .filter(|(_, slots)| !slots.is_empty())
      .single("Transport method that loads the transport anchor")?;
   let future = send_future(ix, send)?;
   let mut poll_slots = slots_in_vtable(ix, future.poll, FUTURE);
   if !poll_slots.contains(&future.slot) {
      poll_slots.push(future.slot);
   }
   let poll = ix.func(future.poll);
   let heap = if matches!(ix.isa, Isa::X86_64 { .. }) {
      allocator::allocator_on_x86(ix, send, future.boxed_by)
   } else {
      HostHeap::default()
   };
   Ok(TransportForHttp {
      send: VtableMethod {
         func:  send.start,
         slots: send_slots,
      },
      request: request::shape_of_request(ix, &send.plain_steps())?,
      poll: VtableMethod {
         func:  future.poll,
         slots: poll_slots,
      },
      response: poll.and_then(|poll| response::shape_of_response(ix, poll.plain_steps())),
      heap,
   })
}

pub(crate) fn slots_in_vtable(
   ix: &CodeMap<'_>,
   method: usize,
   sizes: RangeInclusive<usize>,
) -> Vec<usize> {
   const WIDEST: usize = 64;
   let slots = ix.image.words_leading_to(method).into_iter();
   let slots = slots.filter(|slot| {
      let table = slot.checked_sub(METHOD).and_then(|at| ix.vtable(at));
      table.is_some_and(|table| {
         ix.image.is_function(table.drop) && sizes.contains(&table.size) && table.align <= WIDEST
      })
   });
   slots.settled()
}

struct SendFuture {
   slot:     usize,
   poll:     usize,
   boxed_by: usize,
}

fn send_future(ix: &CodeMap<'_>, send: &Func<'_>) -> Found<SendFuture> {
   const BOXER: usize = 0x80;
   const ALIGN: usize = 8;
   let futures = |func: &Func<'_>| {
      let tables = func.loads().filter_map(|at| {
         let table = ix.vtable(at)?;
         let slot = at.checked_add(METHOD)?;
         let poll = ix.image.one_word_from(slot)?;
         let is_future = FUTURE.contains(&table.size)
            && table.align == ALIGN
            && ix.image.is_function(table.drop)
            && ix.image.is_function(poll);
         is_future.then_some((slot, poll, func.start))
      });
      tables.collect::<Vec<_>>()
   };
   let boxers = ix.funcs(allocator::callees(ix, send));
   let boxers = boxers.iter().filter(|func| func.size() <= BOXER);
   let mut found = boxers.flat_map(futures).settled();
   if found.is_empty() {
      found = futures(send).into_iter().settled();
   }
   found.dedup_by_key(|(slot, ..)| *slot);
   let (slot, poll, boxed_by) = found.into_iter().single("SendFuture vtable")?;
   Ok(SendFuture {
      slot,
      poll,
      boxed_by,
   })
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_rest_of_a_request_lies_around_its_known_fields() {
      let of_size = |size| {
         RequestOptions::of(ShapeOfRequest {
            bytes:  size,
            body:   BodyLayout {
               at:    0x78,
               empty: 2,
            },
            url:    0xB0,
            method: 0xF8,
         })
      };
      let RequestOptions {
         redirect,
         limits_at,
         ids,
         route,
         label,
         flags,
      } = of_size(0x168).unwrap();
      assert_eq!([redirect, limits_at, ids], [0x60, 0xC8, 0x110]);
      assert_eq!([route, label, flags], [0x128, 0x138, 0x160]);
      assert!(of_size(0x170).is_err());
   }
}
