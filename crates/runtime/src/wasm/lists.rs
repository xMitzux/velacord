use wasmtime::component::Resource;

use crate::{
   lists::{
      self,
      ListMark,
      RuleError,
      SideList,
   },
   wasm::{
      Guest,
      bindings::velacord::plugin::lists::{
         ListAbilities,
         Host,
         HostRules,
         ListError,
         Marked,
         SideList as WitList,
      },
      imports::next_id,
   },
};

pub struct Rules {
   owner: u64,
   list:  SideList,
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
      if !(found.hide || found.pin || found.mark) {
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
