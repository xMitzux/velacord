use std::{
   collections::BTreeMap,
   sync::{
      Arc,
      Mutex,
   },
   time::Duration,
};

use phoenix_runtime::{
   Denied,
   DialogPlan,
   KindOfPage,
   LookOfButton,
   LookOfRow,
   NodeOnPage,
   PageCommand,
   PagePlan,
   PageTouch,
};

use super::found;
use crate::{
   gpui::{
      self,
      hosted,
   },
   modal::{
      self,
      ChoiceRow,
      DialogButton,
      DialogSection,
      PageDialogSpec,
      WhenPressed,
   },
   switches::locked,
};

const WAIT_FOR_A_CHOICE: Duration = Duration::from_secs(600);

static OPEN: Mutex<BTreeMap<u64, u64>> = Mutex::new(BTreeMap::new());

pub fn open(id: u64, page: &PagePlan) -> Result<(), Denied> {
   found(modal::hooked())?;
   let window =
      modal::open_page_instead_of(window(id, page), Some(Arc::new(move || dismissed(id))));
   locked(&OPEN).insert(id, window);
   Ok(())
}

pub fn update(id: u64, page: &PagePlan) {
   let open = locked(&OPEN).get(&id).copied();
   if let Some(open) = open {
      modal::swap_page(open, window(id, page));
      modal::recycle_replaced(id, &page.root);
   }
}

pub fn close(id: u64) {
   let open = locked(&OPEN).remove(&id);
   if let Some(open) = open {
      modal::take_page_down(open);
   }
   modal::recycle_page(id);
}

fn dismissed(id: u64) {
   locked(&OPEN).remove(&id);
   modal::recycle_page(id);
   phoenix_runtime::wasm_page_event(id, PageTouch::Dismissed);
}

fn window(id: u64, page: &PagePlan) -> PageDialogSpec {
   let mut root = page.root.clone();
   let below = page.dialog.as_ref().map_or_else(
      || {
         let main = take_main_button(id, &mut root);
         main.map_or_else(Vec::new, |button| vec![DialogSection::Footer(vec![button])])
      },
      |dialog| dialog_parts(id, dialog),
   );
   let mut sections = vec![DialogSection::Tree {
      page: id,
      root,
      on_event: Arc::new(move |event| phoenix_runtime::wasm_page_event(id, event)),
   }];
   sections.extend(below);
   PageDialogSpec {
      title: page.title.clone(),
      sections,
   }
}

fn press(id: u64, key: u32) -> WhenPressed {
   Arc::new(move || phoenix_runtime::wasm_page_event(id, PageTouch::Pressed(key)))
}

fn take_main_button(id: u64, root: &mut NodeOnPage) -> Option<DialogButton> {
   let is_main = |node: &mut NodeOnPage| {
      matches!(node.kind, KindOfPage::Button {
         style: LookOfButton::Primary,
         disabled: false,
         ..
      })
   };
   let main = root.children.pop_if(is_main)?;
   footer_button(id, &main)
}

fn dialog_parts(id: u64, dialog: &DialogPlan) -> Vec<DialogSection> {
   let mut buttons = Vec::new();
   if let Some(footer) = &dialog.footer {
      gather_buttons(id, footer, &mut buttons);
   }
   let about = DialogSection::Dialog {
      size:     dialog.size,
      subtitle: dialog.subtitle.clone(),
   };
   vec![about, DialogSection::Footer(buttons)]
}

fn gather_buttons(id: u64, node: &NodeOnPage, buttons: &mut Vec<DialogButton>) {
   buttons.extend(footer_button(id, node));
   for child in &node.children {
      gather_buttons(id, child, buttons);
   }
}

fn footer_button(id: u64, node: &NodeOnPage) -> Option<DialogButton> {
   let KindOfPage::Button {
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
   Some(DialogButton {
      label:    label.clone(),
      danger:   usable && *style == LookOfButton::Danger,
      primary:  usable && (*active || *style == LookOfButton::Primary),
      on_press: if usable {
         press(id, node.key)
      } else {
         Arc::new(|| {})
      },
   })
}

pub fn choose(title: Option<&str>, message: Option<&str>, choices: &[LookOfRow]) -> Option<u32> {
   let text = message.map(|text| {
      DialogSection::Text {
         title: None,
         text:  text.to_owned(),
      }
   });
   let options = choices.iter().map(|choice| {
      ChoiceRow {
         label:  choice.label.clone(),
         danger: choice.danger,
      }
   });
   let title = title.unwrap_or("Velacord").to_owned();
   let picked = modal::ask(title, text, options.collect(), WAIT_FOR_A_CHOICE);
   u32::try_from(picked).ok()
}

pub fn can_draw(control: PageCommand) -> Result<(), Denied> {
   let is_there = match control {
      PageCommand::Badge => hosted::can_draw_badge(),
      PageCommand::Checkbox => hosted::can_draw_checkbox(),
      PageCommand::Progress => hosted::can_draw_progress(),
      PageCommand::Radio => hosted::can_draw_radio(),
      PageCommand::Segmented => hosted::can_draw_segments(),
      PageCommand::Slider => hosted::can_draw_slider() && modal::has_fields(),
      PageCommand::Card | PageCommand::ListItem | PageCommand::Split | PageCommand::Stat => true,
   };
   found(is_there && modal::hooked() && gpui::can_append_any())
}

#[cfg(test)]
mod tests {
   use phoenix_runtime::{
      Align,
      DialogSize,
      Space,
   };

   use super::*;

   fn button(key: u32, style: LookOfButton, disabled: bool) -> NodeOnPage {
      NodeOnPage {
         key,
         children: Vec::new(),
         kind: KindOfPage::Button {
            label: format!("button {key}"),
            style,
            disabled,
            active: false,
            icon: None,
         },
      }
   }

   fn column(children: Vec<NodeOnPage>) -> NodeOnPage {
      NodeOnPage {
         key: 0,
         children,
         kind: KindOfPage::Column {
            align: Align::Start,
            gap:   Space::Md,
         },
      }
   }

   fn footer(spec: &PageDialogSpec) -> Option<Vec<(&str, bool, bool)>> {
      spec.sections.iter().find_map(|section| {
         match section {
            DialogSection::Footer(buttons) => {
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

   fn left_in_the_page(spec: &PageDialogSpec) -> usize {
      match &spec.sections[0] {
         DialogSection::Tree { root, .. } => root.children.len(),
         _ => panic!("the page comes first"),
      }
   }

   #[test]
   fn the_last_primary_button_moves_below_the_page() {
      let page = |last| {
         PagePlan {
            title:  "Page".to_owned(),
            dialog: None,
            root:   column(vec![button(1, LookOfButton::Secondary, false), last]),
         }
      };
      let moved = window(7, &page(button(2, LookOfButton::Primary, false)));
      assert_eq!(footer(&moved), Some(vec![("button 2", true, false)]));
      assert_eq!(left_in_the_page(&moved), 1);
      for stays in [
         button(2, LookOfButton::Primary, true),
         button(2, LookOfButton::Danger, false),
         column(Vec::new()),
      ] {
         let kept = window(7, &page(stays));
         assert_eq!(footer(&kept), None);
         assert_eq!(left_in_the_page(&kept), 2);
      }
   }

   #[test]
   fn a_dialog_keeps_its_page_and_brings_its_own_footer() {
      let page = PagePlan {
         title:  "Dialog".to_owned(),
         dialog: Some(DialogPlan {
            size:     DialogSize::Small,
            subtitle: None,
            footer:   Some(column(vec![
               button(3, LookOfButton::Danger, false),
               column(vec![button(4, LookOfButton::Primary, true)]),
               button(5, LookOfButton::Primary, false),
            ])),
         }),
         root:   column(vec![button(2, LookOfButton::Primary, false)]),
      };
      let spec = window(7, &page);
      assert_eq!(left_in_the_page(&spec), 1);
      assert!(matches!(spec.sections[1], DialogSection::Dialog { .. }));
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
