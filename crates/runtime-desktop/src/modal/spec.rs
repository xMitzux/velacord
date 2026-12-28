use std::sync::Arc;

#[cfg(any(x86_desktop, target_os = "macos"))]
use phoenix_runtime::PageKind;
use phoenix_runtime::{
   DialogSize,
   PageEvent,
   PageNode,
};

use crate::gpui::BtnVariant;

pub type OnPress = Arc<dyn Fn() + Send + Sync>;
pub type OnTurn = Arc<dyn Fn(bool) + Send + Sync>;
pub type OnText = Arc<dyn Fn(String) + Send + Sync>;
pub type OnEvent = Arc<dyn Fn(PageEvent) + Send + Sync>;

#[derive(Clone)]
pub struct PageModalSpec {
   pub title:    String,
   pub sections: Vec<ModalSection>,
}

#[derive(Clone)]
pub struct ModalButton {
   pub label:    String,
   pub primary:  bool,
   pub danger:   bool,
   pub on_press: OnPress,
}

impl ModalButton {
   pub(super) const fn variant(&self) -> BtnVariant {
      match (self.danger, self.primary) {
         (true, _) => BtnVariant::Critical,
         (false, true) => BtnVariant::Primary,
         (false, false) => BtnVariant::Secondary,
      }
   }
}

#[derive(Clone)]
pub struct ModalRow {
   pub avatar:  Option<String>,
   pub title:   String,
   pub detail:  Option<String>,
   pub buttons: Vec<ModalButton>,
}

#[derive(Clone)]
pub enum ModalSection {
   Tree {
      root:     PageNode,
      page:     u64,
      on_event: OnEvent,
   },
   Dialog {
      size:     DialogSize,
      subtitle: Option<String>,
   },
   Footer(Vec<ModalButton>),
   Buttons {
      buttons: Vec<ModalButton>,
      title:   Option<String>,
   },
   Text {
      text:  String,
      title: Option<String>,
   },
   Notice {
      danger: bool,
      title:  String,
      text:   String,
   },
   Code {
      text:      String,
      title:     Option<String>,
      highlight: bool,
      monospace: bool,
   },
   Badges(Vec<(String, Option<u32>)>),
   Rows {
      rows:        Vec<ModalRow>,
      empty:       Option<String>,
      title:       Option<String>,
      description: Option<String>,
   },
   Switch {
      id:          String,
      checked:     bool,
      label:       String,
      description: Option<String>,
      on_toggle:   OnTurn,
   },
   Select {
      id:          String,
      open:        bool,
      checks:      bool,
      chosen:      String,
      label:       String,
      description: Option<String>,
      options:     Vec<(String, bool, OnPress)>,
      toggle:      OnPress,
   },
   Field {
      id:          String,
      initial:     String,
      multiline:   bool,
      label:       String,
      description: Option<String>,
      on_change:   OnText,
   },
   AddField {
      id:          String,
      placeholder: &'static str,
      add:         ModalButton,
      on_change:   OnText,
   },
}

impl PageModalSpec {
   pub(super) fn footer(&self) -> impl Iterator<Item = &ModalButton> {
      let footers = self.sections.iter().filter_map(|section| {
         match section {
            ModalSection::Footer(buttons) => Some(buttons),
            _ => None,
         }
      });
      footers.flatten()
   }

   #[cfg(any(x86_desktop, target_os = "macos"))]
   pub(super) fn holds_many_lines(&self) -> bool {
      let mut nodes: Vec<&PageNode> = Vec::new();
      for section in &self.sections {
         if let ModalSection::Tree { root, .. } = section {
            nodes.push(root);
         }
      }
      while let Some(node) = nodes.pop() {
         if matches!(node.kind, PageKind::Input {
            multiline: true,
            ..
         }) {
            return true;
         }
         nodes.extend(&node.children);
      }
      false
   }

   pub(super) fn dialog(&self) -> Option<(DialogSize, Option<&str>)> {
      self.sections.iter().find_map(|section| {
         match section {
            ModalSection::Dialog { size, subtitle } => Some((*size, subtitle.as_deref())),
            _ => None,
         }
      })
   }
}
