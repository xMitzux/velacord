use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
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

pub(crate) use self::text::needs_no_argument;
pub use self::{
   badges::Badges,
   nodes::{
      NodeLeaf,
      NodeTooltip,
      node_image,
      node_tooltip,
   },
   sites::SpotInHeader,
   style::{
      NameFont,
      NameHeight,
      StyleForName,
      color_for_name,
      style_for_name,
   },
   svg::SvgInNode,
   text::{
      TextInNode,
      text_in_node,
   },
};

pub const BUILDER_LIMIT: usize = 3;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct HeaderOfMessage {
   pub sites:     Vec<SpotInHeader>,
   pub badges:    Option<Badges>,
   pub add_child: usize,
   pub svg:       SvgInNode,
}

impl HeaderOfMessage {
   #[must_use]
   pub fn common_source(&self) -> Option<usize> {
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

pub fn header_of_message(ix: &CodeMap<'_>) -> Found<HeaderOfMessage> {
   let template = ix.only_text(
      b"\x0fheader-app-tag-\xc0\x00",
      "template of the app tag beside a name",
   )?;
   let builders = ix.plain_loaders(template..template + 1);
   let (starts, count) = (builders.starts(), builders.len());
   if !(2..=BUILDER_LIMIT).contains(&count) {
      return Err(format!("{count} functions build a header app tag"));
   }
   let bodies = builders.iter().map(Func::flat_body).collect::<Vec<_>>();
   let callees = bodies
      .iter()
      .flat_map(|body| body.calls().map(|(_, callee)| callee));
   let mut child_nodes = callees.settled();
   child_nodes.retain(|&callee| comes_from_child(ix, callee));
   let child_node = child_nodes.into_iter().single("header child_node")?;
   let search = sites::Search {
      ix,
      builders: &starts,
      child_node,
      template,
   };
   let sites = starts.iter().zip(&bodies);
   let sites = sites.map(|(&builder, body)| search.site(builder, body));
   Ok(HeaderOfMessage {
      sites:     sites.collect::<Found<_>>()?,
      badges:    badges::badges(ix, &starts, child_node),
      add_child: child_node,
      svg:       svg::svg_in_node(ix, child_node)?,
   })
}

fn comes_from_child(ix: &CodeMap<'_>, func: usize) -> bool {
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
