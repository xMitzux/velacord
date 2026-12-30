use super::{
   boxed_size,
   nodes::NodeLeaf,
};
use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Op,
      flow::Val,
   },
   pick::Pick,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SvgInNode {
   pub leaf:  NodeLeaf,
   pub color: usize,
}

pub(super) fn svg_in_node(ix: &CodeMap<'_>, child_node: usize) -> Found<SvgInNode> {
   const REACH: usize = 11;
   let news = ix.text_uses(b"features_ui/partner.svg").filter_map(|site| {
      let steps = ix.function(site)?.plain_steps();
      let at = steps.iter().position(|step| step.at == site)?;
      let mut after = steps.iter().skip(at + 1).take(REACH);
      after.find_map(|step| step.op.callee())
   });
   let new = news
      .filter(|&callee| !zeroed(ix, callee).is_empty())
      .agreed("node svg_new")?;

   let leaves = ix.call_sites(new).into_iter();
   let leaves = leaves.filter_map(|site| pushed_leaf(ix, &ix.function(site)?.flat_body(), site));
   let leaves = leaves.settled();
   let trees = ix.func(child_node)?.plain_callers();
   let ranked = |outlined: bool| {
      let ranked = leaves.iter().filter_map(|&(push, color)| {
         let push = ix.func(push).ok()?;
         let size = bytes_of_leaf(ix, &push, color, outlined).ok()?;
         let shared = push.plain_callers().and(&trees).len();
         (shared > 0).then_some((shared, (push.start, color, size)))
      });
      ranked.collect::<Vec<_>>()
   };
   let mut found = ranked(false);
   if found.is_empty() {
      found = ranked(true);
   }
   let most = found.iter().map(|&(shared, _)| shared).max();
   let (_, (push, color, size)) = found
      .into_iter()
      .filter(|&(shared, _)| Some(shared) == most)
      .single("pushing an SVG node")?;
   let inside = color >= 4 && color + 4 < size;
   if !inside || !zeroed(ix, new).contains(&color) {
      return Err(format!(
         "a node SVG of {size:#x} bytes has no color at {color:#x}"
      ));
   }
   Ok(SvgInNode {
      leaf: NodeLeaf { new, push, size },
      color,
   })
}

fn zeroed(ix: &CodeMap<'_>, func: usize) -> Vec<usize> {
   const HEAD: usize = 24;
   let out = ix.isa.sret();
   let steps = ix.func(func).map(|func| func.head(HEAD));
   let steps = steps.unwrap_or_default();
   let kept = steps.iter().find_map(|step| {
      match step.op {
         Op::Move { dst, src } if src == out => Some(dst),
         _ => None,
      }
   });
   let path = steps.iter().find_map(|step| {
      match step.op {
         Op::Offset { reg, base, disp } if [reg, base] == [out; 2] && disp >= 8 => Some(disp),
         _ => None,
      }
   });
   let Some((kept, path)) = kept.zip(path) else {
      return Vec::new();
   };
   let stores = steps.iter().filter_map(|step| step.op.store());
   let zeroed = stores.filter(|&(value, into)| {
      into.base == kept && into.size == 4 && (4..path).contains(&into.disp) && ix.isa.is_zero(value)
   });
   zeroed.filter_map(|(_, into)| into.field()).collect()
}

fn pushed_leaf(ix: &CodeMap<'_>, body: &Body, site: usize) -> Option<(usize, usize)> {
   const REACH: usize = 24;
   let new = body.line(body.find(site)?)?;
   new.op().callee()?;
   let leaf = new.reg(ix.isa.sret()).stack()?;
   let mut tag = None;
   for line in body.after(new.at).take(REACH) {
      let mut words = line.op().stores().filter(|(_, into)| into.size == 4);
      if let Some((_, into)) = words.find(|&(value, _)| line.number(value) == Some(1)) {
         tag = line.on_stack(into);
      }
      if let Some(push) = line.op().callee()
         && matches!(line.arg(1), Val::Stack(_))
      {
         return Some((push, usize::try_from(tag? - leaf).ok()?));
      }
   }
   None
}

fn bytes_of_leaf(ix: &CodeMap<'_>, push: &Func<'_>, color: usize, outlined: bool) -> Found<usize> {
   const LARGEST: usize = 0x100;
   let mut bodies = vec![push.body()];
   bodies.extend(push.call(0).ok().map(|boxer| boxer.body()));
   if outlined {
      let steps = push.plain_steps();
      let callees = steps.iter().filter_map(|step| step.op.callee());
      let callees = callees.filter_map(|callee| ix.func(callee).ok());
      bodies.extend(callees.map(|callee| callee.flat_body()));
   }
   let sizes = bodies.iter().flat_map(Body::calls);
   let sizes = sizes.filter_map(|(line, callee)| {
      let size = match (boxed_size(&line), line.arg(0)) {
         (Some(size), _) => size,
         (None, Val::Imm(size)) if aligns_words(ix, callee) => size,
         _ => return None,
      };
      usize::try_from(size).ok()
   });
   sizes
      .filter(|size| (color + 8..=LARGEST).contains(size))
      .agreed("bytes of an SVG node")
}

fn aligns_words(ix: &CodeMap<'_>, callee: usize) -> bool {
   const SHORT: usize = 0x40;
   let short = ix.func(callee).ok().filter(|func| func.size() <= SHORT);
   short.is_some_and(|func| {
      let body = func.body();
      body.calls().any(|(line, _)| line.arg(0) == Val::Imm(8))
   })
}
