use wasmtime::component::Resource;

use crate::{
   lists::{
      self,
      DmHeading,
      DmLayout,
      HeadingAction,
      ListMark,
      SideList,
   },
   wasm::{
      Guest,
      bindings::velacord::api::lists::{
         GroupWish,
         Host,
         HostChatList,
         HostRuleSet,
         Label,
         PowerSet,
         Sorting,
         Which,
      },
      next_id,
      trouble::{
         Trouble,
         platform,
      },
   },
};

pub struct Rules {
   owner: u64,
   list:  SideList,
}

pub struct ChatList;

impl Drop for ChatList {
   fn drop(&mut self) {
      if let Some(platform) = crate::platform() {
         platform.watch_dm_menus(false);
         if let Err(err) = platform.set_dm_layout(DmLayout::default()) {
            log::warn!("dm list: clearing the layout: {err:?}");
         }
      }
   }
}

#[must_use]
pub const fn wish(action: HeadingAction) -> GroupWish {
   match action {
      HeadingAction::Rename => GroupWish::Rename,
      HeadingAction::ChangeColor => GroupWish::Recolor,
      HeadingAction::MoveUp => GroupWish::Up,
      HeadingAction::MoveDown => GroupWish::Down,
      HeadingAction::Delete => GroupWish::Remove,
   }
}

fn layout(sorting: Sorting) -> DmLayout {
   let headings = sorting.groups.into_iter().map(|group| {
      DmHeading {
         id:        group.key,
         at:        group.before as usize,
         title:     group.title,
         color:     group.color,
         collapsed: group.closed,
      }
   });
   DmLayout {
      headings: headings.collect(),
      hidden:   sorting.hidden,
      order:    sorting.order,
   }
}

impl Drop for Rules {
   fn drop(&mut self) {
      lists::drop_owner(self.owner);
   }
}

const fn side_list(which: Which) -> SideList {
   match which {
      Which::Servers => SideList::Servers,
      Which::Chats => SideList::DirectMessages,
      Which::Channels => SideList::Channels,
      Which::Members => SideList::Members,
   }
}

fn abilities_of(list: SideList) -> lists::Abilities {
   crate::platform().map_or_else(lists::Abilities::default, |platform| {
      platform.list_abilities(list)
   })
}

impl Host for Guest {
   fn powers(&mut self, which: Which) -> PowerSet {
      let found = abilities_of(side_list(which));
      PowerSet {
         mark: found.mark,
         hide: found.hide,
         pin:  found.pin,
      }
   }

   fn rules(&mut self, which: Which) -> Result<Resource<Rules>, Trouble> {
      platform()?;
      let list = side_list(which);
      let found = abilities_of(list);
      if !(found.hide || found.pin || found.mark || found.fade) {
         return Err(Trouble::OtherBuild);
      }
      self.keep(Rules {
         owner: next_id(),
         list,
      })
   }

   fn chats(&mut self) -> Result<Resource<ChatList>, Trouble> {
      let platform = platform()?;
      if !platform.dm_layouts() {
         return Err(Trouble::OtherBuild);
      }
      let list = self.keep(ChatList)?;
      platform.watch_dm_menus(true);
      Ok(list)
   }
}

impl HostChatList for Guest {
   fn sort(&mut self, list: Resource<ChatList>, sorting: Sorting) -> Result<(), Trouble> {
      self.table.get(&list).map_err(|_| Trouble::Failed)?;
      platform()?.set_dm_layout(layout(sorting))?;
      Ok(())
   }

   fn menu_open_on(&mut self, list: Resource<ChatList>) -> Option<u64> {
      self.table.get(&list).ok()?;
      crate::platform()?.dm_menu_channel()
   }

   fn reset(&mut self, list: Resource<ChatList>) {
      if self.table.get(&list).is_ok()
         && let Some(platform) = crate::platform()
         && let Err(err) = platform.set_dm_layout(DmLayout::default())
      {
         log::warn!("dm list: clearing the layout: {err:?}");
      }
   }

   fn drop(&mut self, list: Resource<ChatList>) -> wasmtime::Result<()> {
      self.table.delete(list)?;
      Ok(())
   }
}

impl Guest {
   fn rule(
      &self,
      rules: &Resource<Rules>,
      allowed: impl FnOnce(lists::Abilities) -> bool,
   ) -> Result<(u64, SideList), Trouble> {
      let rules = self.table.get(rules).map_err(|_| Trouble::Failed)?;
      if allowed(abilities_of(rules.list)) {
         Ok((rules.owner, rules.list))
      } else {
         Err(Trouble::OtherBuild)
      }
   }
}

impl HostRuleSet for Guest {
   fn label(&mut self, rules: Resource<Rules>, labels: Vec<Label>) -> Result<(), Trouble> {
      let (owner, list) = self.rule(&rules, |can| can.mark || labels.is_empty())?;
      let marks = labels.into_iter().map(|label| {
         (label.about, ListMark {
            text:  label.text,
            color: label.color,
         })
      });
      lists::mark(owner, list, marks.collect())?;
      Ok(())
   }

   fn pin(&mut self, rules: Resource<Rules>, ids: Vec<u64>) -> Result<(), Trouble> {
      let (owner, list) = self.rule(&rules, |can| can.pin || ids.is_empty())?;
      lists::pin(owner, list, &ids)?;
      Ok(())
   }

   fn hide(&mut self, rules: Resource<Rules>, ids: Vec<u64>) -> Result<(), Trouble> {
      let (owner, list) = self.rule(&rules, |can| can.hide || ids.is_empty())?;
      lists::hide(owner, list, &ids)?;
      Ok(())
   }

   fn fade(&mut self, rules: Resource<Rules>, ids: Vec<u64>) -> Result<(), Trouble> {
      let (owner, list) = self.rule(&rules, |can| can.fade || ids.is_empty())?;
      lists::fade(owner, list, &ids)?;
      Ok(())
   }

   fn without_buttons(&mut self, rules: Resource<Rules>, ids: Vec<u64>) -> Result<(), Trouble> {
      let (owner, list) = self.rule(&rules, |can| can.fade || ids.is_empty())?;
      lists::hide_buttons(owner, list, &ids)?;
      Ok(())
   }

   fn reset(&mut self, rules: Resource<Rules>) {
      if let Ok(rules) = self.table.get(&rules) {
         lists::clear(rules.owner, rules.list);
      }
   }

   fn drop(&mut self, rules: Resource<Rules>) -> wasmtime::Result<()> {
      self.table.delete(rules)?;
      Ok(())
   }
}
