use wasmtime::component::Resource;

use super::{
   pages::redraw,
   tree::{
      DEEPEST,
      Misfit,
      Tree,
   },
};
use crate::{
   Person as Shown,
   wasm::{
      Guest,
      bindings::velacord::api::view::{
         Host,
         HostNode,
         Lettering,
         Part,
         Person,
         Words,
      },
      trouble::{
         Trouble,
         platform,
      },
   },
};

pub struct Node(Tree);

fn drawable(part: Part) -> Result<Part, Trouble> {
   let Some(control) = part.control() else {
      return Ok(part);
   };
   let refused = match platform()?.page_command(control) {
      Ok(()) => return Ok(part),
      Err(refused) => Trouble::from(refused),
   };
   let missing = matches!(refused, Trouble::OtherSystem | Trouble::OtherBuild);
   let simpler = part.simpler().filter(|_| missing);
   drawable(simpler.ok_or(refused)?)
}

impl Guest {
   pub(super) fn tree(&self, node: &Resource<Node>) -> Result<Tree, Trouble> {
      let node = self.table.get(node).map_err(|_| Trouble::Failed)?;
      Ok(node.0.clone())
   }

   fn check(&self, part: &Part) -> Result<(), Trouble> {
      self.may_show(part.pictures())?;
      if part.makes_sense() {
         Ok(())
      } else {
         Err(Trouble::Invalid)
      }
   }
}

impl Host for Guest {}

impl HostNode for Guest {
   fn new(&mut self, tag: u32, part: Part) -> Result<Resource<Node>, Trouble> {
      self.check(&part)?;
      let part = drawable(part)?;
      self.keep(Node(Tree::new(tag, part)))
   }

   fn change(&mut self, node: Resource<Node>, part: Part) -> Result<(), Trouble> {
      self.check(&part)?;
      let tree = self.tree(&node)?;
      if tree.data().change(part)? {
         tree.refresh_button();
      }
      redraw(&tree);
      Ok(())
   }

   fn put(&mut self, node: Resource<Node>, child: Resource<Node>, before: Option<Resource<Node>>) {
      let (Ok(parent), Ok(child)) = (self.tree(&node), self.tree(&child)) else {
         return;
      };
      let before = before.and_then(|before| self.tree(&before).ok());
      let old = match parent.put_in(&child, before.as_ref()) {
         Ok(old) => old,
         Err(Misfit::TooDeep) => {
            log::warn!(
               "[{}] what it draws has over {DEEPEST} layers",
               self.plugin.name
            );
            return;
         },
         Err(Misfit::IsAPage | Misfit::IsAbove) => return,
      };
      for changed in old.iter().filter(|old| !old.is(&parent)).chain([&parent]) {
         changed.refresh_button();
         redraw(changed);
      }
   }

   fn take(&mut self, node: Resource<Node>, child: Resource<Node>) {
      if let (Ok(parent), Ok(child)) = (self.tree(&node), self.tree(&child))
         && parent.take_out(&child)
      {
         parent.refresh_button();
         redraw(&parent);
      }
   }

   fn fill_in(&mut self, node: Resource<Node>, text: String) {
      if let Ok(tree) = self.tree(&node) {
         {
            let mut data = tree.data();
            data.typed = Some(text);
            data.filled = data.filled.wrapping_add(1);
         }
         redraw(&tree);
      }
   }

   fn color_code(&mut self, node: Resource<Node>, on: bool) -> Result<(), Trouble> {
      let tree = self.tree(&node)?;
      {
         let mut data = tree.data();
         let Part::Words(Words {
            lettering: Lettering::Code,
            ..
         }) = data.part
         else {
            return Err(Trouble::Invalid);
         };
         data.highlight = on;
      }
      redraw(&tree);
      Ok(())
   }

   fn opens_profile(&mut self, node: Resource<Node>, of: Option<Person>) -> Result<(), Trouble> {
      let tree = self.tree(&node)?;
      if !matches!(tree.data().part, Part::Item(_)) {
         return Err(Trouble::Invalid);
      }
      if of.is_some() {
         platform()?.profile_cards()?;
      }
      tree.data().profile = of.map(|person| {
         Shown {
            user:    person.id,
            channel: person.channel,
            guild:   person.guild,
         }
      });
      redraw(&tree);
      Ok(())
   }

   fn drop(&mut self, node: Resource<Node>) -> wasmtime::Result<()> {
      self.release(node)
   }
}
