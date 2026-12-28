use std::ops::RangeInclusive;

use crate::{
   Found,
   index::{
      Func,
      Index,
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
   allocator::host_allocator,
   plugin::{
      ERROR_AT,
      ERROR_KIND,
      PluginRequests,
      arc_inner_size,
      plugin_requests,
      response_drop,
      transport_arc,
      transport_error,
   },
};

pub const HEADER_MAP_SIZE: usize = 0x60;
pub const BODY_SIZE: usize = 0x38;
pub const STRING_SIZE: usize = 0x18;
pub const BUFFERED_RESULT_SIZE: usize = 0x80;
pub const STREAMED_RESULT_SIZE: usize = 0x1C8;
pub const STREAMED_BODY: usize = 0x178;
pub const STREAMED_HEADERS: usize = STREAMED_BODY - HEADER_MAP_SIZE;

const METHOD: usize = 24;
const FUTURE: RangeInclusive<usize> = 0x100..=0x4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RequestLayout {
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
pub struct RequestExtras {
   pub redirect: usize,
   pub timeouts: usize,
   pub ids:      usize,
   pub route:    usize,
   pub label:    usize,
   pub flags:    usize,
}

impl RequestExtras {
   pub fn of(request: RequestLayout) -> Found<Self> {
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
      take(HEADER_MAP_SIZE);
      let redirect = take(REDIRECT);
      let body = take(BODY_SIZE);
      let url = take(STRING_SIZE);
      let timeouts = take(TIMEOUTS);
      let method = take(STRING_SIZE);
      let [ids, route, label, flags] = [IDS, ROUTE, LABEL, FLAGS].map(take);
      let known = RequestLayout {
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
         timeouts,
         ids,
         route,
         label,
         flags,
      })
   }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ResponseLayout {
   Buffered,
   Streamed { status: usize },
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct HttpTransport {
   pub send:     VtableMethod,
   pub request:  RequestLayout,
   pub poll:     VtableMethod,
   pub response: Found<ResponseLayout>,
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

pub fn http_transport(ix: &Index<'_>) -> Found<HttpTransport> {
   const TRANSPORT: RangeInclusive<usize> = 1..=0x2000;
   if ix.image.pointer_width != 8 {
      return Err("the image is not 64-bit".to_owned());
   }
   let users = ix.text_users(b"a host file body needs the host's transport");
   let sends = users.iter().map(|func| {
      let slots = vtable_slots(ix, func.start, TRANSPORT);
      (func, slots)
   });
   let (send, send_slots) = sends
      .filter(|(_, slots)| !slots.is_empty())
      .single("Transport method that loads the transport anchor")?;
   let future = send_future(ix, send)?;
   let mut poll_slots = vtable_slots(ix, future.poll, FUTURE);
   if !poll_slots.contains(&future.slot) {
      poll_slots.push(future.slot);
   }
   let poll = ix.func(future.poll);
   let heap = if matches!(ix.isa, Isa::X86_64 { .. }) {
      allocator::x86_allocator(ix, send, future.boxed_by)
   } else {
      HostHeap::default()
   };
   Ok(HttpTransport {
      send: VtableMethod {
         func:  send.start,
         slots: send_slots,
      },
      request: request::request_layout(ix, &send.flat_steps())?,
      poll: VtableMethod {
         func:  future.poll,
         slots: poll_slots,
      },
      response: poll.and_then(|poll| response::response_layout(ix, poll.flat_steps())),
      heap,
   })
}

pub(crate) fn vtable_slots(
   ix: &Index<'_>,
   method: usize,
   sizes: RangeInclusive<usize>,
) -> Vec<usize> {
   const WIDEST: usize = 64;
   let slots = ix.image.pointers_to(method).into_iter();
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

fn send_future(ix: &Index<'_>, send: &Func<'_>) -> Found<SendFuture> {
   const BOXER: usize = 0x80;
   const ALIGN: usize = 8;
   let futures = |func: &Func<'_>| {
      let tables = func.loads().into_iter().filter_map(|at| {
         let table = ix.vtable(at)?;
         let slot = at.checked_add(METHOD)?;
         let poll = ix.image.read_usize(slot)?;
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
         RequestExtras::of(RequestLayout {
            bytes:  size,
            body:   BodyLayout {
               at:    0x78,
               empty: 2,
            },
            url:    0xB0,
            method: 0xF8,
         })
      };
      let RequestExtras {
         redirect,
         timeouts,
         ids,
         route,
         label,
         flags,
      } = of_size(0x168).unwrap();
      assert_eq!([redirect, timeouts, ids], [0x60, 0xC8, 0x110]);
      assert_eq!([route, label, flags], [0x128, 0x138, 0x160]);
      assert!(of_size(0x170).is_err());
   }
}
