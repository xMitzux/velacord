use wasmtime::component::Resource;

use crate::{
   lists::{
      self,
      DmHeading,
      DmLayout as Layout,
      HeadingAction,
      ListMark,
      RuleError,
      SideList,
   },
   wasm::{
      Guest,
      bindings::velacord::plugin::lists::{
         DmLayout,
         HeadingAction as WitAction,
         Host,
         HostDmList,
         HostRules,
         ListAbilities,
         ListError,
         Marked,
         SideList as WitList,
      },
      next_id,
   },
};

pub struct Rules {
   owner: u64,
   list:  SideList,
}

pub struct DmList;

impl Drop for DmList {
   fn drop(&mut self) {
      if let Some(platform) = crate::platform() {
         platform.watch_dm_menus(false);
         if let Err(err) = platform.set_dm_layout(Layout::default()) {
            log::warn!("dm list: clearing the layout: {err:?}");
         }
      }
   }
}

pub const fn heading_action(action: HeadingAction) -> WitAction {
   match action {
      HeadingAction::Rename => WitAction::Rename,
      HeadingAction::ChangeColor => WitAction::ChangeColor,
      HeadingAction::MoveUp => WitAction::MoveUp,
      HeadingAction::MoveDown => WitAction::MoveDown,
      HeadingAction::Delete => WitAction::Delete,
   }
}

fn layout(given: DmLayout) -> Layout {
   Layout {
      hidden:   given.hidden,
      order:    given.order,
      headings: given
         .headings
         .into_iter()
         .map(|heading| {
            DmHeading {
               id:        heading.id,
               at:        heading.at as usize,
               title:     heading.title,
               color:     heading.color,
               collapsed: heading.collapsed,
            }
         })
         .collect(),
   }
}

impl Drop for Rules {
   fn drop(&mut self) {
      lists::drop_owner(self.owner);
   }
}

const fn side_list(list: WitList) -> SideList {
   match list {
      WitList::Servers => SideList::Servers,
      WitList::DirectMessages => SideList::DirectMessages,
      WitList::Channels => SideList::Channels,
      WitList::Members => SideList::Members,
   }
}

fn abilities_of(list: SideList) -> lists::Abilities {
   crate::platform().map_or_else(lists::Abilities::default, |platform| {
      platform.list_abilities(list)
   })
}

const fn refused(err: &RuleError) -> ListError {
   match err {
      RuleError::TooMany => ListError::TooMany,
   }
}

impl Host for Guest {
   fn abilities(&mut self, list: WitList) -> ListAbilities {
      let found = abilities_of(side_list(list));
      ListAbilities {
         hide: found.hide,
         pin:  found.pin,
         mark: found.mark,
      }
   }

   fn rules_for(&mut self, list: WitList) -> Result<Resource<Rules>, ListError> {
      if crate::platform().is_none() {
         return Err(ListError::NotOnThisPlatform);
      }
      let list = side_list(list);
      let found = abilities_of(list);
      if !(found.hide || found.pin || found.mark || found.fade) {
         return Err(ListError::NotInThisBuild);
      }
      self
         .table
         .push(Rules {
            owner: next_id(),
            list,
         })
         .map_err(|_| ListError::NotOnThisPlatform)
   }

   fn dm_list_for(&mut self) -> Result<Resource<DmList>, ListError> {
      let platform = crate::platform().ok_or(ListError::NotOnThisPlatform)?;
      if !platform.dm_layouts() {
         return Err(ListError::NotInThisBuild);
      }
      let list = self
         .table
         .push(DmList)
         .map_err(|_| ListError::NotOnThisPlatform)?;
      platform.watch_dm_menus(true);
      Ok(list)
   }
}

impl HostDmList for Guest {
   fn set(&mut self, list: Resource<DmList>, given: DmLayout) -> Result<(), ListError> {
      self
         .table
         .get(&list)
         .map_err(|_| ListError::NotOnThisPlatform)?;
      let platform = crate::platform().ok_or(ListError::NotOnThisPlatform)?;
      platform
         .set_dm_layout(layout(given))
         .map_err(|err| refused(&err))
   }

   fn clear(&mut self, list: Resource<DmList>) {
      if self.table.get(&list).is_ok()
         && let Some(platform) = crate::platform()
         && let Err(err) = platform.set_dm_layout(Layout::default())
      {
         log::warn!("dm list: clearing the layout: {err:?}");
      }
   }

   fn menu_channel(&mut self, list: Resource<DmList>) -> Option<u64> {
      self.table.get(&list).ok()?;
      crate::platform()?.dm_menu_channel()
   }

   fn drop(&mut self, list: Resource<DmList>) -> wasmtime::Result<()> {
      self.table.delete(list)?;
      Ok(())
   }
}

impl Guest {
   fn rule(
      &self,
      rules: &Resource<Rules>,
      allowed: impl FnOnce(lists::Abilities) -> bool,
   ) -> Result<(u64, SideList), ListError> {
      let rules = self
         .table
         .get(rules)
         .map_err(|_| ListError::NotOnThisPlatform)?;
      if allowed(abilities_of(rules.list)) {
         Ok((rules.owner, rules.list))
      } else {
         Err(ListError::NotInThisBuild)
      }
   }
}

impl HostRules for Guest {
   fn hide(&mut self, rules: Resource<Rules>, ids: Vec<u64>) -> Result<(), ListError> {
      let (owner, list) = self.rule(&rules, |can| can.hide || ids.is_empty())?;
      lists::hide(owner, list, &ids).map_err(|err| refused(&err))
   }

   fn pin(&mut self, rules: Resource<Rules>, ids: Vec<u64>) -> Result<(), ListError> {
      let (owner, list) = self.rule(&rules, |can| can.pin || ids.is_empty())?;
      lists::pin(owner, list, &ids).map_err(|err| refused(&err))
   }

   fn mark(&mut self, rules: Resource<Rules>, marks: Vec<Marked>) -> Result<(), ListError> {
      let (owner, list) = self.rule(&rules, |can| can.mark || marks.is_empty())?;
      let marks = marks
         .into_iter()
         .map(|marked| {
            (marked.id, ListMark {
               text:  marked.mark.text,
               color: marked.mark.color,
            })
         })
         .collect();
      lists::mark(owner, list, marks).map_err(|err| refused(&err))
   }

   fn fade(&mut self, rules: Resource<Rules>, ids: Vec<u64>) -> Result<(), ListError> {
      let (owner, list) = self.rule(&rules, |can| can.fade || ids.is_empty())?;
      lists::fade(owner, list, &ids).map_err(|err| refused(&err))
   }

   fn hide_buttons(&mut self, rules: Resource<Rules>, ids: Vec<u64>) -> Result<(), ListError> {
      let (owner, list) = self.rule(&rules, |can| can.fade || ids.is_empty())?;
      lists::hide_buttons(owner, list, &ids).map_err(|err| refused(&err))
   }

   fn clear(&mut self, rules: Resource<Rules>) {
      if let Ok(rules) = self.table.get(&rules) {
         lists::clear(rules.owner, rules.list);
      }
   }

   fn drop(&mut self, rules: Resource<Rules>) -> wasmtime::Result<()> {
      self.table.delete(rules)?;
      Ok(())
   }
}
