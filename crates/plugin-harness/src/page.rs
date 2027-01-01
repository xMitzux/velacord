use phoenix_runtime::{
   KindOfPage,
   NodeOnPage,
   PagePlan,
   PageTouch,
};

use crate::app::App;

pub struct Page<'app> {
   app:  &'app App,
   id:   u64,
   spec: PagePlan,
}

fn gather<'page>(node: &'page NodeOnPage, into: &mut Vec<&'page NodeOnPage>) {
   into.push(node);
   for child in &node.children {
      gather(child, into);
   }
}

impl<'app> Page<'app> {
   pub(crate) const fn new(app: &'app App, id: u64, spec: PagePlan) -> Self {
      Self { app, id, spec }
   }

   #[must_use]
   pub fn title(&self) -> &str {
      &self.spec.title
   }

   fn nodes(&self) -> Vec<&NodeOnPage> {
      let mut nodes = Vec::new();
      gather(&self.spec.root, &mut nodes);
      let dialog = self.spec.dialog.as_ref();
      if let Some(footer) = dialog.and_then(|dialog| dialog.footer.as_ref()) {
         gather(footer, &mut nodes);
      }
      nodes
   }

   fn all<'page, T>(&'page self, want: impl Fn(&'page NodeOnPage) -> Option<T>) -> Vec<T> {
      self.nodes().into_iter().filter_map(want).collect()
   }

   #[must_use]
   pub fn texts(&self) -> Vec<&str> {
      self.all(|node| {
         match &node.kind {
            KindOfPage::Text { text, .. } => Some(text.as_str()),
            _ => None,
         }
      })
   }

   #[must_use]
   pub fn cards(&self) -> Vec<&str> {
      self.all(|node| {
         match &node.kind {
            KindOfPage::Card { title, .. } => title.as_deref(),
            _ => None,
         }
      })
   }

   #[must_use]
   pub fn images(&self) -> Vec<&str> {
      self.all(|node| {
         match &node.kind {
            KindOfPage::Image { url, .. } => Some(url.as_str()),
            _ => None,
         }
      })
   }

   #[must_use]
   pub fn buttons(&self) -> Vec<&str> {
      self.all(button)
   }

   pub fn press(&self, label: &str) {
      let key = self.key(label, button);
      self.tell(PageTouch::Pressed(key));
   }

   pub fn check(&self, label: &str, on: bool) {
      let key = self.key(label, |node| {
         match &node.kind {
            KindOfPage::Checkbox { label, .. } => Some(label.as_str()),
            _ => None,
         }
      });
      self.tell(PageTouch::Toggled(key, on));
   }

   pub fn write(&self, text: &str) {
      let fields =
         self.all(|node| matches!(node.kind, KindOfPage::Input { .. }).then_some(node.key));
      let [field] = fields[..] else {
         panic!("the page has {} fields to write in, not one", fields.len());
      };
      self.tell(PageTouch::Typed(field, text.to_owned()));
   }

   pub fn write_in(&self, hint: &str, text: &str) {
      let key = self.key(hint, |node| {
         match &node.kind {
            KindOfPage::Input { placeholder, .. } => Some(placeholder.as_str()),
            _ => None,
         }
      });
      self.tell(PageTouch::Typed(key, text.to_owned()));
   }

   pub fn pick(&self, label: &str) {
      let picked = self.all(|node| {
         let KindOfPage::Select { entries, .. } = &node.kind else {
            return None;
         };
         let entry = entries.iter().find(|entry| entry.label == label)?;
         Some((node.key, entry.value.clone()))
      });
      let [(key, value)] = &picked[..] else {
         panic!(
            "{} lists on the page offer {label:?}, not one",
            picked.len()
         );
      };
      self.tell(PageTouch::Typed(*key, value.clone()));
   }

   pub fn slide(&self, label: &str, value: f32) {
      let key = self.slider(label).key;
      self.tell(PageTouch::Typed(key, value.to_string()));
   }

   #[must_use]
   pub fn slid(&self, label: &str) -> f32 {
      match self.slider(label).kind {
         KindOfPage::Slider { value, .. } => value,
         _ => unreachable!("only a slider is found here"),
      }
   }

   fn slider(&self, label: &str) -> &NodeOnPage {
      let is_label =
         |node: &NodeOnPage| matches!(&node.kind, KindOfPage::Text { text, .. } if text == label);
      self
         .nodes()
         .into_iter()
         .filter(|node| node.children.iter().any(is_label))
         .flat_map(|node| &node.children)
         .find(|node| matches!(node.kind, KindOfPage::Slider { .. }))
         .unwrap_or_else(|| panic!("the page has no slider called {label:?}"))
   }

   fn key<'page>(
      &'page self,
      label: &str,
      shown: impl Fn(&'page NodeOnPage) -> Option<&'page str>,
   ) -> u32 {
      let labels = self.all(&shown);
      let mut nodes = self.nodes().into_iter();
      nodes
         .find(|node| shown(node) == Some(label))
         .unwrap_or_else(|| panic!("the page has no {label:?}, only {labels:?}"))
         .key
   }

   fn tell(&self, event: PageTouch) {
      phoenix_runtime::wasm_page_event(self.id, event);
      self.app.settle();
   }
}

const fn button(node: &NodeOnPage) -> Option<&str> {
   match &node.kind {
      KindOfPage::Button { label, .. } => Some(label.as_str()),
      _ => None,
   }
}
