use std::{
   collections::BTreeMap,
   sync::Mutex,
};

use phoenix_runtime::{
   ButtonSpec,
   ButtonStyle,
   IconSpec,
   MountSlot,
   PanelSpec,
   UiRefusal,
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

static MOUNTED: Mutex<BTreeMap<u64, MountSlot>> = Mutex::new(BTreeMap::new());

pub fn mount(id: u64, slot: MountSlot, button: &ButtonSpec) -> Result<(), UiRefusal> {
   found(match slot {
      MountSlot::AccountActions => buttons::account_hooked(),
      MountSlot::ComposerActions => buttons::hooked(),
      MountSlot::GifPicker => gif_picker::buttons_ready(),
      MountSlot::HeaderActions => toolbar::ready(),
      MountSlot::ServerList => server_list::ready(),
   })?;
   locked(&MOUNTED).insert(id, slot);
   draw(id, slot, button);
   Ok(())
}

pub fn update(id: u64, button: &ButtonSpec) {
   let slot = locked(&MOUNTED).get(&id).copied();
   if let Some(slot) = slot {
      draw(id, slot, button);
   }
}

pub fn unmount(id: u64) {
   let slot = locked(&MOUNTED).remove(&id);
   match slot {
      Some(MountSlot::AccountActions | MountSlot::ComposerActions) => buttons::remove(&[id]),
      Some(MountSlot::GifPicker) => gif_picker::remove(id),
      Some(MountSlot::HeaderActions) => toolbar::remove(id),
      Some(MountSlot::ServerList) => server_list::remove(&[id]),
      None => folder_icons::remove(id),
   }
}

fn draw(id: u64, slot: MountSlot, button: &ButtonSpec) {
   let label = button.label.clone();
   match slot {
      MountSlot::AccountActions => buttons::set(Place::Account, small(id, button)),
      MountSlot::ComposerActions => buttons::set(Place::Composer, small(id, button)),
      MountSlot::GifPicker => gif_picker::set_button(small(id, button), button.menu.clone()),
      MountSlot::ServerList => server_list::set(server_list::Button { label, id }),
      MountSlot::HeaderActions => {
         let named = match &button.icon {
            Some(IconSpec::Mana(name)) => context_menu::map_icon(Some(name)),
            _ => None,
         };
         if let Some(icon) = named.or_else(|| context_menu::map_icon(None)) {
            toolbar::set(id, icon, label);
         }
      },
   }
}

fn small(id: u64, button: &ButtonSpec) -> Button {
   let (tint, background) = match button.style {
      ButtonStyle::Danger => (Some(danger()), Some(BEHIND_DANGER)),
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
   let themed = mana_theme::read_token("status-danger");
   mana_theme::color_to_argb(themed.unwrap_or_else(|| mana_theme::velacord_palette().danger))
}

pub fn show_panel(id: u64, spec: &PanelSpec) {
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
