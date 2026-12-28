use std::{
   collections::BTreeMap,
   sync::{
      Arc,
      Mutex,
   },
   time::Duration,
};

use phoenix_runtime::{
   ButtonStyle,
   ChoiceSpec,
   DialogSpec,
   PageControl,
   PageEvent,
   PageKind,
   PageNode,
   PageSpec,
   UiRefusal,
};

use super::found;
use crate::{
   gpui::{
      self,
      hosted,
   },
   modal::{
      self,
      ChoiceOption,
      ModalButton,
      ModalSection,
      OnPress,
      PageModalSpec,
   },
   switches::locked,
};

const WAIT_FOR_A_CHOICE: Duration = Duration::from_secs(600);

static OPEN: Mutex<BTreeMap<u64, u64>> = Mutex::new(BTreeMap::new());

pub fn open(id: u64, page: &PageSpec) -> Result<(), UiRefusal> {
   found(modal::hooked())?;
   let window = modal::open_page_closing(window(id, page), Some(Arc::new(move || dismissed(id))));
   locked(&OPEN).insert(id, window);
   Ok(())
}

pub fn update(id: u64, page: &PageSpec) {
   let open = locked(&OPEN).get(&id).copied();
   if let Some(open) = open {
      modal::replace_page(open, window(id, page));
      modal::recycle_replaced(id, &page.root);
   }
}

pub fn close(id: u64) {
   let open = locked(&OPEN).remove(&id);
   if let Some(open) = open {
      modal::close_page(open);
   }
   modal::recycle_page(id);
}

fn dismissed(id: u64) {
   locked(&OPEN).remove(&id);
   modal::recycle_page(id);
   phoenix_runtime::wasm_page_event(id, PageEvent::Dismissed);
}

fn window(id: u64, page: &PageSpec) -> PageModalSpec {
   let mut root = page.root.clone();
   let below = page.dialog.as_ref().map_or_else(
      || {
         let main = take_main_button(id, &mut root);
         main.map_or_else(Vec::new, |button| vec![ModalSection::Footer(vec![button])])
      },
      |dialog| dialog_parts(id, dialog),
   );
   let mut sections = vec![ModalSection::Tree {
      page: id,
      root,
      on_event: Arc::new(move |event| phoenix_runtime::wasm_page_event(id, event)),
   }];
   sections.extend(below);
   PageModalSpec {
      title: page.title.clone(),
      sections,
   }
}

fn press(id: u64, key: u32) -> OnPress {
   Arc::new(move || phoenix_runtime::wasm_page_event(id, PageEvent::Pressed(key)))
}

fn take_main_button(id: u64, root: &mut PageNode) -> Option<ModalButton> {
   let is_main = |node: &mut PageNode| {
      matches!(node.kind, PageKind::Button {
         style: ButtonStyle::Primary,
         disabled: false,
         ..
      })
   };
   let main = root.children.pop_if(is_main)?;
   footer_button(id, &main)
}

fn dialog_parts(id: u64, dialog: &DialogSpec) -> Vec<ModalSection> {
   let mut buttons = Vec::new();
   if let Some(footer) = &dialog.footer {
      gather_buttons(id, footer, &mut buttons);
   }
   let about = ModalSection::Dialog {
      size:     dialog.size,
      subtitle: dialog.subtitle.clone(),
   };
   vec![about, ModalSection::Footer(buttons)]
}

fn gather_buttons(id: u64, node: &PageNode, buttons: &mut Vec<ModalButton>) {
   buttons.extend(footer_button(id, node));
   for child in &node.children {
      gather_buttons(id, child, buttons);
   }
}

fn footer_button(id: u64, node: &PageNode) -> Option<ModalButton> {
   let PageKind::Button {
      label,
      style,
      active,
      disabled,
      ..
   } = &node.kind
   else {
      return None;
   };
   let usable = !disabled;
   Some(ModalButton {
      label:    label.clone(),
      danger:   usable && *style == ButtonStyle::Danger,
      primary:  usable && (*active || *style == ButtonStyle::Primary),
      on_press: if usable {
         press(id, node.key)
      } else {
         Arc::new(|| {})
      },
   })
}

pub fn choose(title: Option<&str>, message: Option<&str>, choices: &[ChoiceSpec]) -> Option<u32> {
   let text = message.map(|text| {
      ModalSection::Text {
         title: None,
         text:  text.to_owned(),
      }
   });
   let options = choices.iter().map(|choice| {
      ChoiceOption {
         label:  choice.label.clone(),
         danger: choice.danger,
      }
   });
   let title = title.unwrap_or("Velacord").to_owned();
   let picked = modal::ask(title, text, options.collect(), WAIT_FOR_A_CHOICE);
   u32::try_from(picked).ok()
}

pub fn can_draw(control: PageControl) -> Result<(), UiRefusal> {
   let is_there = match control {
      PageControl::Badge => hosted::has_badge(),
      PageControl::Checkbox => hosted::has_checkbox(),
      PageControl::Progress => hosted::has_progress(),
      PageControl::Radio => hosted::has_radio(),
      PageControl::Segmented => hosted::has_segmented(),
      PageControl::Slider => hosted::has_slider() && modal::has_entities(),
      PageControl::Card | PageControl::ListItem | PageControl::Split | PageControl::Stat => true,
   };
   found(is_there && modal::hooked() && gpui::supports_push_any())
}

#[cfg(test)]
mod tests {
   use phoenix_runtime::{
      Align,
      DialogSize,
      Space,
   };

   use super::*;

   fn button(key: u32, style: ButtonStyle, disabled: bool) -> PageNode {
      PageNode {
         key,
         children: Vec::new(),
         kind: PageKind::Button {
            label: format!("button {key}"),
            style,
            disabled,
            active: false,
            icon: None,
         },
      }
   }

   fn column(children: Vec<PageNode>) -> PageNode {
      PageNode {
         key: 0,
         children,
         kind: PageKind::Column {
            align: Align::Start,
            gap:   Space::Md,
         },
      }
   }

   fn footer(spec: &PageModalSpec) -> Option<Vec<(&str, bool, bool)>> {
      spec.sections.iter().find_map(|section| {
         match section {
            ModalSection::Footer(buttons) => {
               Some(
                  buttons
                     .iter()
                     .map(|button| (button.label.as_str(), button.primary, button.danger))
                     .collect(),
               )
            },
            _ => None,
         }
      })
   }

   fn left_in_the_page(spec: &PageModalSpec) -> usize {
      match &spec.sections[0] {
         ModalSection::Tree { root, .. } => root.children.len(),
         _ => panic!("the page comes first"),
      }
   }

   #[test]
   fn the_last_primary_button_moves_below_the_page() {
      let page = |last| {
         PageSpec {
            title:  "Page".to_owned(),
            dialog: None,
            root:   column(vec![button(1, ButtonStyle::Secondary, false), last]),
         }
      };
      let moved = window(7, &page(button(2, ButtonStyle::Primary, false)));
      assert_eq!(footer(&moved), Some(vec![("button 2", true, false)]));
      assert_eq!(left_in_the_page(&moved), 1);
      for stays in [
         button(2, ButtonStyle::Primary, true),
         button(2, ButtonStyle::Danger, false),
         column(Vec::new()),
      ] {
         let kept = window(7, &page(stays));
         assert_eq!(footer(&kept), None);
         assert_eq!(left_in_the_page(&kept), 2);
      }
   }

   #[test]
   fn a_dialog_keeps_its_page_and_brings_its_own_footer() {
      let page = PageSpec {
         title:  "Dialog".to_owned(),
         dialog: Some(DialogSpec {
            size:     DialogSize::Small,
            subtitle: None,
            footer:   Some(column(vec![
               button(3, ButtonStyle::Danger, false),
               column(vec![button(4, ButtonStyle::Primary, true)]),
               button(5, ButtonStyle::Primary, false),
            ])),
         }),
         root:   column(vec![button(2, ButtonStyle::Primary, false)]),
      };
      let spec = window(7, &page);
      assert_eq!(left_in_the_page(&spec), 1);
      assert!(matches!(spec.sections[1], ModalSection::Dialog { .. }));
      assert_eq!(
         footer(&spec),
         Some(vec![
            ("button 3", false, true),
            ("button 4", false, false),
            ("button 5", true, false),
         ])
      );
   }
}
