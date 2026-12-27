use wasmtime::component::Resource;

use super::{
   UiError,
   pages::redraw,
   platform,
   refusal,
   tree::{
      DEEPEST,
      Made,
      Misfit,
      Tree,
   },
   ui::{
      self,
      Component,
      HostNode,
      TextStyle,
   },
};
use crate::{
   Person,
   wasm::Guest,
};

pub struct Node(Tree);

fn words(badge: ui::Badge) -> Made {
   Made::Component(Component::Text(ui::Text {
      value: badge.text,
      color: badge.color,
      style: TextStyle::Label,
   }))
}

impl Guest {
   pub(super) fn tree(&self, node: &Resource<Node>) -> Result<Tree, UiError> {
      let node = self
         .table
         .get(node)
         .map_err(|_| UiError::NotOnThisPlatform)?;
      Ok(node.0.clone())
   }

   fn check(&self, made: &Made) -> Result<(), UiError> {
      self.may_show(made.pictures())?;
      if made.makes_sense() {
         Ok(())
      } else {
         Err(UiError::Invalid)
      }
   }

   fn make(&mut self, tag: u32, made: Made) -> Result<Resource<Node>, UiError> {
      self.check(&made)?;
      if let Some(control) = made.control() {
         platform()?.page_control(control).map_err(refusal)?;
      }
      let node = self.table.push(Node(Tree::new(tag, made)));
      node.map_err(|_| UiError::NotOnThisPlatform)
   }

   fn make_or(&mut self, tag: u32, made: Made, instead: Made) -> Result<Resource<Node>, UiError> {
      match self.make(tag, made) {
         Err(UiError::NotOnThisPlatform | UiError::NotFoundInThisBuild) => self.make(tag, instead),
         node => node,
      }
   }

   fn remake(&self, node: &Resource<Node>, made: Made) -> Result<(), UiError> {
      self.check(&made)?;
      let tree = self.tree(node)?;
      let mut data = tree.data();
      if !data.made.like(&made) {
         return Err(UiError::WrongKind);
      }
      let component = matches!(made, Made::Component(_));
      data.made = made;
      if !component {
         data.typed = None;
      }
      drop(data);
      if component {
         tree.update_button();
      }
      redraw(&tree);
      Ok(())
   }

   fn remake_or(&self, node: &Resource<Node>, made: Made, instead: Made) -> Result<(), UiError> {
      match self.remake(node, made) {
         Err(UiError::WrongKind) => self.remake(node, instead),
         done => done,
      }
   }
}

macro_rules! made {
   ($($create:ident $update:ident $what:ident;)*) => {
      $(
         fn $create(&mut self, tag: u32, what: ui::$what) -> Result<Resource<Node>, UiError> {
            self.make(tag, Made::$what(what))
         }

         fn $update(&mut self, node: Resource<Node>, what: ui::$what) -> Result<(), UiError> {
            self.remake(&node, Made::$what(what))
         }
      )*
   };
}

impl HostNode for Guest {
   made! {
      create update Component;
      create_select update_select Select;
      create_checkbox update_checkbox Checkbox;
      create_slider update_slider Slider;
      create_progress update_progress Progress;
      create_card update_card Card;
      create_stat update_stat Stat;
      create_list_item update_list_item ListItem;
   }

   fn create_segmented(&mut self, tag: u32, select: ui::Select) -> Result<Resource<Node>, UiError> {
      self.make(tag, Made::Segmented(select))
   }

   fn update_segmented(&mut self, node: Resource<Node>, select: ui::Select) -> Result<(), UiError> {
      self.remake(&node, Made::Segmented(select))
   }

   fn create_radio(&mut self, tag: u32, select: ui::Select) -> Result<Resource<Node>, UiError> {
      self.make_or(tag, Made::Radio(select.clone()), Made::Segmented(select))
   }

   fn update_radio(&mut self, node: Resource<Node>, select: ui::Select) -> Result<(), UiError> {
      self.remake_or(&node, Made::Radio(select.clone()), Made::Segmented(select))
   }

   fn create_badge(&mut self, tag: u32, badge: ui::Badge) -> Result<Resource<Node>, UiError> {
      self.make_or(tag, Made::Badge(badge.clone()), words(badge))
   }

   fn update_badge(&mut self, node: Resource<Node>, badge: ui::Badge) -> Result<(), UiError> {
      self.remake_or(&node, Made::Badge(badge.clone()), words(badge))
   }

   fn create_split(&mut self, tag: u32, split: ui::Split) -> Result<Resource<Node>, UiError> {
      self.make(tag, Made::Split(split))
   }

   fn insert(
      &mut self,
      node: Resource<Node>,
      child: Resource<Node>,
      before: Option<Resource<Node>>,
   ) {
      let (Ok(parent), Ok(child)) = (self.tree(&node), self.tree(&child)) else {
         return;
      };
      let before = before.and_then(|before| self.tree(&before).ok());
      let old = match parent.put_in(&child, before.as_ref()) {
         Ok(old) => old,
         Err(Misfit::TooDeep) => {
            log::warn!("[{}] a node tree passed {DEEPEST} levels", self.plugin.name);
            return;
         },
         Err(Misfit::IsAPage | Misfit::IsAbove) => return,
      };
      for changed in old.iter().filter(|old| !old.is(&parent)).chain([&parent]) {
         changed.update_button();
         redraw(changed);
      }
   }

   fn remove(&mut self, node: Resource<Node>, child: Resource<Node>) {
      if let (Ok(parent), Ok(child)) = (self.tree(&node), self.tree(&child))
         && parent.take_out(&child)
      {
         parent.update_button();
         redraw(&parent);
      }
   }

   fn set_input(&mut self, node: Resource<Node>, text: String) {
      if let Ok(tree) = self.tree(&node) {
         tree.data().typed = Some(text);
         redraw(&tree);
      }
   }

   fn set_code_highlight(&mut self, node: Resource<Node>, enabled: bool) -> Result<(), UiError> {
      let tree = self.tree(&node)?;
      {
         let mut data = tree.data();
         let Made::Component(Component::Text(ui::Text {
            style: TextStyle::Code,
            ..
         })) = data.made
         else {
            return Err(UiError::WrongKind);
         };
         data.highlight = enabled;
      }
      redraw(&tree);
      Ok(())
   }

   fn set_profile(
      &mut self,
      node: Resource<Node>,
      person: Option<ui::Person>,
   ) -> Result<(), UiError> {
      let tree = self.tree(&node)?;
      if !matches!(tree.data().made, Made::ListItem(_)) {
         return Err(UiError::WrongKind);
      }
      if person.is_some() {
         platform()?.profile_cards().map_err(refusal)?;
      }
      tree.data().profile = person.map(|person| {
         Person {
            user:    person.user,
            channel: person.channel,
            guild:   person.guild,
         }
      });
      redraw(&tree);
      Ok(())
   }

   fn drop(&mut self, node: Resource<Node>) -> wasmtime::Result<()> {
      self.table.delete(node)?;
      Ok(())
   }
}
