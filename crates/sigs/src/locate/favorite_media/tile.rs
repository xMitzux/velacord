use std::collections::BTreeSet;

use iced_x86::{
   Mnemonic,
   OpKind,
   Register,
};

use super::flow::{
   self,
   Abi,
   Body,
   Val,
};
use crate::{
   Found,
   index::Index,
   only,
};

const OUT: usize = 0;
const ITEM: usize = 1;
const TILE_ITEM: usize = 3;
const STRING: i64 = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TileFields {
   pub url:     usize,
   pub src:     usize,
   pub gif_src: usize,
   pub width:   usize,
   pub height:  usize,
}

pub fn tile_fields(ix: &Index<'_>, render: usize) -> Found<TileFields> {
   let abi = Abi::of(ix.isa)?;
   let body = Body::at(ix, abi, render).ok_or("GIF tile render is unreadable")?;
   let sources = body
      .flow(ix)
      .calls
      .iter()
      .filter(|call| call.int(ITEM) == Some(Val::Arg(TILE_ITEM)))
      .filter_map(|call| call.target)
      .collect::<BTreeSet<_>>();
   only(
      sources
         .into_iter()
         .filter_map(|func| source_fields(ix, abi, func))
         .collect(),
      "GIF tile sources",
   )
}

pub fn clones_strings(ix: &Index<'_>, clone: usize, fields: [usize; 3]) -> Found<bool> {
   let abi = Abi::of(ix.isa)?;
   let Some(body) = Body::at(ix, abi, clone) else {
      return Ok(false);
   };
   let flow = body.flow(ix);
   let mut clones = BTreeSet::new();
   for field in fields {
      let from = Val::FieldAddr(ITEM, i64::try_from(field).map_err(|err| err.to_string())?);
      let Some(call) = flow.calls.iter().find(|call| {
         matches!(call.int(OUT), Some(Val::Frame(_))) && call.int(ITEM) == Some(from)
      }) else {
         return Ok(false);
      };
      clones.extend(call.target);
   }
   Ok(clones.len() == 1)
}

fn source_fields(ix: &Index<'_>, abi: Abi, func: usize) -> Option<TileFields> {
   let body = Body::at(ix, abi, func)?;
   if body.code.first()?.ip() != func as u64 {
      return None;
   }
   let flow = body.flow(ix);
   let [first, second, ..] = &flow.calls[..] else {
      return None;
   };
   let Some(Val::Field(ITEM, text)) = first.int(0) else {
      return None;
   };
   let src = text - 8;
   let pair = [
      Some(Val::Field(ITEM, src + 8)),
      Some(Val::Field(ITEM, src + 16)),
   ];
   if first.ints().get(..2)? != pair || second.ints().get(..2)? != pair {
      return None;
   }
   let item = body
      .code
      .iter()
      .take_while(|insn| !flow::is_call(insn))
      .find(|insn| {
         insn.mnemonic() == Mnemonic::Mov
            && insn.op0_kind() == OpKind::Register
            && insn.op1_kind() == OpKind::Register
            && insn.op1_register() == abi.reg(ITEM)
      })?
      .op0_register();
   let uses = |mnemonic: Mnemonic, size: usize| {
      body
         .code
         .iter()
         .filter(|insn| {
            insn.mnemonic() == mnemonic
               && insn.op0_kind() == OpKind::Register
               && insn.op0_register().size() == size
               && insn.op1_kind() == OpKind::Memory
               && [item, abi.reg(ITEM)].contains(&insn.memory_base())
               && insn.memory_index() == Register::None
         })
         .map(|insn| insn.memory_displacement64().cast_signed())
         .collect::<BTreeSet<_>>()
   };
   let urls = flow
      .calls
      .iter()
      .filter_map(|call| {
         match (call.int(OUT), call.int(ITEM)) {
            (Some(Val::Frame(_)), Some(Val::FieldAddr(ITEM, at))) if at != src => Some((at, call.target?)),
            _ => None,
         }
      })
      .collect();
   let (url, clone) = only(urls, "copied urls").ok()?;
   let picks = flow
      .calls
      .iter()
      .filter(|call| {
         call.target == Some(clone)
            && matches!(call.int(OUT), Some(Val::Frame(_)))
            && call.int(ITEM) == Some(Val::FieldAddr(ITEM, src))
      })
      .map(|call| call.index)
      .collect();
   let picked = only(picks, "picked sources").ok()?;
   let chosen = body.code[second.index..picked].iter().any(|insn| {
      matches!(insn.mnemonic(), Mnemonic::Cmove | Mnemonic::Cmovne)
         && insn.op0_register().size() == 8
         && insn.op1_kind() == OpKind::Register
   });
   let others = uses(Mnemonic::Lea, 8)
      .into_iter()
      .filter(|at| ![url, src].contains(at))
      .collect();
   let gif_src = only(others, "second sources").ok()?;
   let texts = [src + 8, src + 16, gif_src + 8, gif_src + 16];
   let words = uses(Mnemonic::Mov, 8);
   let rest = words
      .iter()
      .copied()
      .filter(|at| !texts.contains(at))
      .collect();
   let width = only(rest, "sizes").ok()?;
   let strings = [url, src, gif_src];
   let apart = strings
      .iter()
      .all(|&at| !(at - 7..at + STRING).contains(&width))
      && (url - src).abs() >= STRING
      && (url - gif_src).abs() >= STRING
      && (src - gif_src).abs() >= STRING;
   if !chosen || !apart || !texts.iter().all(|at| words.contains(at)) {
      return None;
   }
   Some(TileFields {
      url:     usize::try_from(url).ok()?,
      src:     usize::try_from(src).ok()?,
      gif_src: usize::try_from(gif_src).ok()?,
      width:   usize::try_from(width).ok()?,
      height:  usize::try_from(width + 4).ok()?,
   })
}
