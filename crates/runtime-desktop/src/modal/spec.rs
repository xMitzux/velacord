use std::sync::Arc;

#[cfg(any(x86_desktop, target_os = "macos"))]
use phoenix_runtime::KindOfPage;
use phoenix_runtime::{
   DialogSize,
   NodeOnPage,
   PageTouch,
};

use crate::gpui::ButtonKind;

pub type WhenPressed = Arc<dyn Fn() + Send + Sync>;
pub type OnTurn = Arc<dyn Fn(bool) + Send + Sync>;
pub type OnText = Arc<dyn Fn(String) + Send + Sync>;
pub type OnEvent = Arc<dyn Fn(PageTouch) + Send + Sync>;

#[derive(Clone)]
pub struct PageDialogSpec {
   pub title:    String,
   pub sections: Vec<DialogSection>,
}

#[derive(Clone)]
pub struct DialogButton {
   pub label:    String,
   pub primary:  bool,
   pub danger:   bool,
   pub on_press: WhenPressed,
}

impl DialogButton {
   pub(super) const fn variant(&self) -> ButtonKind {
      match (self.danger, self.primary) {
         (true, _) => ButtonKind::Critical,
         (false, true) => ButtonKind::Primary,
         (false, false) => ButtonKind::Secondary,
      }
   }
}

#[derive(Clone)]
pub struct ModalRow {
   pub avatar:  Option<String>,
   pub title:   String,
   pub detail:  Option<String>,
   pub buttons: Vec<DialogButton>,
}

#[derive(Clone)]
pub enum DialogSection {
   Tree {
      root:     NodeOnPage,
      page:     u64,
      on_event: OnEvent,
   },
   Dialog {
      size:     DialogSize,
      subtitle: Option<String>,
   },
   Footer(Vec<DialogButton>),
   Buttons {
      buttons: Vec<DialogButton>,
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
      options:     Vec<(String, bool, WhenPressed)>,
      toggle:      WhenPressed,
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
      add:         DialogButton,
      on_change:   OnText,
   },
}

impl PageDialogSpec {
   pub(super) fn footer(&self) -> impl Iterator<Item = &DialogButton> {
      let footers = self.sections.iter().filter_map(|section| {
         match section {
            DialogSection::Footer(buttons) => Some(buttons),
            _ => None,
         }
      });
      footers.flatten()
   }

   #[cfg(any(x86_desktop, target_os = "macos"))]
   pub(super) fn holds_many_lines(&self) -> bool {
      let mut nodes: Vec<&NodeOnPage> = Vec::new();
      for section in &self.sections {
         if let DialogSection::Tree { root, .. } = section {
            nodes.push(root);
         }
      }
      while let Some(node) = nodes.pop() {
         if matches!(node.kind, KindOfPage::Input {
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
            DialogSection::Dialog { size, subtitle } => Some((*size, subtitle.as_deref())),
            _ => None,
         }
      })
   }
}
