use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Line,
      Value,
      flow::{
         self,
         Val,
      },
   },
   pick::Pick,
};

mod badges;
mod nodes;
mod sites;
mod style;
mod svg;
mod text;

pub(crate) use self::text::takes_nothing;
pub use self::{
   badges::Badges,
   nodes::{
      NodeLeaf,
      NodeTooltip,
      node_image,
      node_tooltip,
   },
   sites::HeaderSite,
   style::{
      NameFont,
      NameHeight,
      NameStyle,
      name_color,
      name_style,
   },
   svg::NodeSvg,
   text::{
      NodeText,
      node_text,
   },
};

pub const MAX_HEADER_BUILDERS: usize = 3;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct MessageHeader {
   pub sites:     Vec<HeaderSite>,
   pub badges:    Option<Badges>,
   pub add_child: usize,
   pub svg:       NodeSvg,
}

impl MessageHeader {
   #[must_use]
   pub fn shared_producer(&self) -> Option<usize> {
      let producers = self.sites.iter().map(|site| site.make_name);
      let uses = |wanted: &usize| {
         producers
            .clone()
            .filter(|producer| producer == wanted)
            .count()
      };
      producers.clone().max_by_key(uses)
   }

   fn builders(&self) -> Vec<usize> {
      self.sites.iter().map(|site| site.builder).settled()
   }
}

pub fn message_header(ix: &CodeMap<'_>) -> Found<MessageHeader> {
   let templates = ix.text(b"\x0fheader-app-tag-\xc0\x00").into_iter();
   let template = templates.single("header app tag template")?;
   let builders = ix.flat_loaders(template..template + 1);
   if !(2..=MAX_HEADER_BUILDERS).contains(&builders.len()) {
      return Err(format!(
         "{} functions build a header app tag",
         builders.len()
      ));
   }
   let bodies = builders.iter().map(|func| (func.start, func.flat_body()));
   let bodies = bodies.collect::<Vec<_>>();
   let callees = bodies.iter().flat_map(|(_, body)| body.calls());
   let callees = callees.map(|(_, callee)| callee).settled().into_iter();
   let child_node = callees
      .filter(|&callee| is_child_node(ix, callee))
      .single("header child_node")?;
   let starts = builders.starts();
   let search = sites::Search {
      ix,
      builders: &starts,
      child_node,
      template,
   };
   let sites = bodies
      .iter()
      .map(|(builder, body)| search.site(*builder, body));
   Ok(MessageHeader {
      sites:     sites.collect::<Found<_>>()?,
      badges:    badges::badges(ix, &starts, child_node),
      add_child: child_node,
      svg:       svg::node_svg(ix, child_node)?,
   })
}

fn is_child_node(ix: &CodeMap<'_>, func: usize) -> bool {
   const HEAD: usize = 20;
   const CHILD_IN_LEAF: isize = 8;
   let (Ok(func), Some(child)) = (ix.func(func), ix.isa.arg(1)) else {
      return false;
   };
   let body = Body::given(ix, func.head(HEAD), &[(child, 0)]);
   let mut tags = Vec::new();
   let mut children = Vec::new();
   for line in body.lines().take_while(|line| !flow::calls(line.step)) {
      let Some((value, place)) = ix.stored(line.step) else {
         continue;
      };
      let is_child = value == Value::Reg(child) && line.reg(child).given() == Some(0);
      match place.size {
         4 if ix.isa.is_zero(value) => tags.extend(line.on_stack(place)),
         8 if is_child => children.extend(line.on_stack(place)),
         _ => {},
      }
   }
   tags
      .iter()
      .any(|tag| children.contains(&(tag + CHILD_IN_LEAF)))
}

fn boxed_size(line: &Line<'_>) -> Option<u64> {
   match (line.arg(0), line.arg(1)) {
      (Val::Imm(8), Val::Imm(size)) | (Val::Imm(size), Val::Imm(8)) => Some(size),
      _ => None,
   }
}
