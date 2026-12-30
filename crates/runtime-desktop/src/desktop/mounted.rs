use std::{
   collections::BTreeMap,
   sync::Mutex,
};

use phoenix_runtime::{
   ButtonParts,
   ButtonSpot,
   Denied,
   IconChoice,
   LookOfButton,
   PanelPlan,
};

use super::found;
use crate::{
   composer::buttons::{
      self,
      Button,
      Place,
   },
   context_menu,
   folder_icons,
   gif_picker,
   icons,
   mana_theme,
   server_list,
   switches::locked,
   toolbar,
   user_panel,
};

const ACTIVE: u32 = 0xFF58_65F2;
const BEHIND_DANGER: u32 = 0x3800_0000;

static MOUNTED: Mutex<BTreeMap<u64, ButtonSpot>> = Mutex::new(BTreeMap::new());

pub fn mount(id: u64, slot: ButtonSpot, button: &ButtonParts) -> Result<(), Denied> {
   found(match slot {
      ButtonSpot::AccountActions => buttons::watches_account(),
      ButtonSpot::ComposerActions => buttons::hooked(),
      ButtonSpot::GifPicker => gif_picker::can_draw_buttons(),
      ButtonSpot::HeaderActions => toolbar::ready(),
      ButtonSpot::ServerList => server_list::ready(),
   })?;
   locked(&MOUNTED).insert(id, slot);
   draw(id, slot, button);
   Ok(())
}

pub fn update(id: u64, button: &ButtonParts) {
   let slot = locked(&MOUNTED).get(&id).copied();
   if let Some(slot) = slot {
      draw(id, slot, button);
   }
}

pub fn unmount(id: u64) {
   let slot = locked(&MOUNTED).remove(&id);
   let remove: fn(u64) = match slot {
      Some(ButtonSpot::AccountActions | ButtonSpot::ComposerActions) => |id| buttons::remove(&[id]),
      Some(ButtonSpot::GifPicker) => gif_picker::remove,
      Some(ButtonSpot::HeaderActions) => toolbar::remove,
      Some(ButtonSpot::ServerList) => |id| server_list::remove(&[id]),
      None => folder_icons::remove,
   };
   remove(id);
}

fn draw(id: u64, slot: ButtonSpot, button: &ButtonParts) {
   let label = button.label.clone();
   match slot {
      ButtonSpot::AccountActions => buttons::set(Place::Account, small(id, button)),
      ButtonSpot::ComposerActions => buttons::set(Place::Composer, small(id, button)),
      ButtonSpot::GifPicker => gif_picker::set_button(small(id, button), button.menu.clone()),
      ButtonSpot::ServerList => server_list::set(server_list::Button { label, id }),
      ButtonSpot::HeaderActions => {
         let named = match &button.icon {
            Some(IconChoice::Mana(name)) => context_menu::match_icon(Some(name)),
            _ => None,
         };
         if let Some(icon) = named.or_else(|| context_menu::match_icon(None)) {
            toolbar::set(id, icon, label);
         }
      },
   }
}

fn small(id: u64, button: &ButtonParts) -> Button {
   let (tint, background) = match button.style {
      LookOfButton::Danger => (Some(danger()), Some(BEHIND_DANGER)),
      _ => (button.active.then_some(ACTIVE), None),
   };
   Button {
      id,
      label: button.label.clone(),
      tint,
      background,
      icon: button.icon.as_ref().and_then(icons::path),
   }
}

fn danger() -> u32 {
   let themed = mana_theme::token_value("status-danger");
   themed
      .unwrap_or_else(|| mana_theme::velacord_palette().danger)
      .to_argb_u32()
}

pub fn present_panel(id: u64, spec: &PanelPlan) {
   let buttons = spec.buttons.iter().map(|button| {
      user_panel::Button {
         id:     button.id,
         icon:   button.icon.as_ref().and_then(icons::path),
         label:  button.label.clone(),
         active: button.active,
      }
   });
   let progress = spec.progress.clone().map(|progress| {
      user_panel::Progress {
         value: progress.value,
         start: progress.start,
         end:   progress.end,
      }
   });
   user_panel::set(user_panel::Panel {
      id,
      progress,
      buttons: buttons.collect(),
      image: spec.image.clone(),
      title: spec.title.clone(),
      subtitle: spec.subtitle.clone(),
   });
}
