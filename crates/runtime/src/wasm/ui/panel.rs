use wasmtime::component::Resource;

use super::{
   UiError,
   icons::picture,
   mounts,
   platform,
   refusal,
   ui,
};
use crate::{
   PanelButtonSpec,
   PanelSpec,
   ProgressSpec,
   wasm::{
      Guest,
      next_id,
   },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Button {
   tag: u32,
   id:  u64,
}

pub struct UserPanel {
   id:      u64,
   buttons: Vec<Button>,
}

impl Drop for UserPanel {
   fn drop(&mut self) {
      for button in &self.buttons {
         mounts::let_go(button.id);
      }
      if let Some(platform) = crate::platform() {
         platform.remove_user_panel(self.id);
      }
   }
}

struct Match {
   buttons: Vec<Button>,
   fresh:   Vec<Button>,
   gone:    Vec<Button>,
}

fn match_up(
   tags: impl IntoIterator<Item = u32>,
   mut old: Vec<Button>,
   mut id: impl FnMut() -> u64,
) -> Match {
   let mut fresh = Vec::new();
   let buttons = tags.into_iter().map(|tag| {
      if let Some(at) = old.iter().position(|button| button.tag == tag) {
         return old.remove(at);
      }
      let button = Button { tag, id: id() };
      fresh.push(button);
      button
   });
   let buttons = buttons.collect();
   Match {
      buttons,
      fresh,
      gone: old,
   }
}

impl Guest {
   fn panel(&self, panel: ui::Panel, ids: &[Button]) -> PanelSpec {
      let allowed = |url: &str| self.plugin.permissions.image(url);
      let buttons = panel.buttons.into_iter().zip(ids).map(|(button, known)| {
         let icon = button.icon.filter(|icon| picture(icon).is_none_or(allowed));
         PanelButtonSpec {
            id:     known.id,
            icon:   icon.map(Into::into),
            label:  button.label,
            active: button.active,
         }
      });
      PanelSpec {
         buttons:  buttons.collect(),
         image:    panel.image.filter(|url| allowed(url)),
         title:    panel.title,
         subtitle: panel.subtitle,
         progress: panel.progress.map(|progress| {
            ProgressSpec {
               value: progress.value.clamp(0.0, 1.0),
               start: progress.start,
               end:   progress.end,
            }
         }),
      }
   }

   fn show_panel(&mut self, shown: &Resource<UserPanel>, panel: Option<ui::Panel>) {
      let Ok(user_panel) = self.table.get_mut(shown) else {
         return;
      };
      let id = user_panel.id;
      let tags = panel
         .iter()
         .flat_map(|panel| &panel.buttons)
         .map(|button| button.tag);
      let matched = match_up(tags, std::mem::take(&mut user_panel.buttons), next_id);
      user_panel.buttons.clone_from(&matched.buttons);
      for button in matched.fresh {
         mounts::hold(button.id, self.target(button.tag));
      }
      for button in matched.gone {
         mounts::let_go(button.id);
      }
      let spec = panel.map(|panel| self.panel(panel, &matched.buttons));
      if let Some(platform) = crate::platform() {
         platform.show_user_panel(id, spec.as_ref());
      }
   }

   pub(super) fn new_panel(
      &mut self,
      panel: Option<ui::Panel>,
   ) -> Result<Resource<UserPanel>, UiError> {
      platform()?.user_panels().map_err(refusal)?;
      let empty = UserPanel {
         id:      next_id(),
         buttons: Vec::new(),
      };
      let shown = self.table.push(empty).map_err(|_| UiError::Failed)?;
      self.show_panel(&shown, panel);
      Ok(shown)
   }
}

impl ui::HostUserPanel for Guest {
   fn update(&mut self, shown: Resource<UserPanel>, panel: Option<ui::Panel>) {
      self.show_panel(&shown, panel);
   }

   fn drop(&mut self, shown: Resource<UserPanel>) -> wasmtime::Result<()> {
      self.table.delete(shown)?;
      Ok(())
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn tags_and_ids(buttons: &[Button]) -> Vec<(u32, u64)> {
      buttons
         .iter()
         .map(|button| (button.tag, button.id))
         .collect()
   }

   #[test]
   fn a_button_that_stays_keeps_its_number() {
      let mut last = 10;
      let mut id = || {
         last += 1;
         last
      };
      let first = match_up([7, 8, 8], Vec::new(), &mut id);
      assert_eq!(tags_and_ids(&first.buttons), [(7, 11), (8, 12), (8, 13)]);
      assert_eq!(first.fresh, first.buttons);
      let second = match_up([8, 9, 8], first.buttons, &mut id);
      assert_eq!(tags_and_ids(&second.buttons), [(8, 12), (9, 14), (8, 13)]);
      assert_eq!(tags_and_ids(&second.fresh), [(9, 14)]);
      assert_eq!(tags_and_ids(&second.gone), [(7, 11)]);
      let last = match_up([], second.buttons, &mut id);
      assert!(last.buttons.is_empty() && last.fresh.is_empty() && last.gone.len() == 3);
   }
}
