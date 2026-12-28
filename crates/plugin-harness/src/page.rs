use phoenix_runtime::{
   PageEvent,
   PageKind,
   PageNode,
   PageSpec,
};

use crate::app::App;

pub struct Page<'app> {
   app:  &'app App,
   id:   u64,
   spec: PageSpec,
}

fn gather<'page>(node: &'page PageNode, into: &mut Vec<&'page PageNode>) {
   into.push(node);
   for child in &node.children {
      gather(child, into);
   }
}

impl<'app> Page<'app> {
   pub(crate) const fn new(app: &'app App, id: u64, spec: PageSpec) -> Self {
      Self { app, id, spec }
   }

   #[must_use]
   pub fn title(&self) -> &str {
      &self.spec.title
   }

   fn nodes(&self) -> Vec<&PageNode> {
      let mut nodes = Vec::new();
      gather(&self.spec.root, &mut nodes);
      let dialog = self.spec.dialog.as_ref();
      if let Some(footer) = dialog.and_then(|dialog| dialog.footer.as_ref()) {
         gather(footer, &mut nodes);
      }
      nodes
   }

   fn all<'page, T>(&'page self, want: impl Fn(&'page PageNode) -> Option<T>) -> Vec<T> {
      self.nodes().into_iter().filter_map(want).collect()
   }

   #[must_use]
   pub fn texts(&self) -> Vec<&str> {
      self.all(|node| {
         match &node.kind {
            PageKind::Text { text, .. } => Some(text.as_str()),
            _ => None,
         }
      })
   }

   #[must_use]
   pub fn images(&self) -> Vec<&str> {
      self.all(|node| {
         match &node.kind {
            PageKind::Image { url, .. } => Some(url.as_str()),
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
      self.tell(PageEvent::Pressed(key));
   }

   pub fn check(&self, label: &str, on: bool) {
      let key = self.key(label, |node| {
         match &node.kind {
            PageKind::Checkbox { label, .. } => Some(label.as_str()),
            _ => None,
         }
      });
      self.tell(PageEvent::Toggled(key, on));
   }

   pub fn write(&self, text: &str) {
      let fields = self.all(|node| matches!(node.kind, PageKind::Input { .. }).then_some(node.key));
      let [field] = fields[..] else {
         panic!("the page has {} fields to write in, not one", fields.len());
      };
      self.tell(PageEvent::Typed(field, text.to_owned()));
   }

   fn key<'page>(
      &'page self,
      label: &str,
      shown: impl Fn(&'page PageNode) -> Option<&'page str>,
   ) -> u32 {
      let labels = self.all(&shown);
      let mut nodes = self.nodes().into_iter();
      nodes
         .find(|node| shown(node) == Some(label))
         .unwrap_or_else(|| panic!("the page has no {label:?}, only {labels:?}"))
         .key
   }

   fn tell(&self, event: PageEvent) {
      phoenix_runtime::wasm_page_event(self.id, event);
      self.app.settle();
   }
}

const fn button(node: &PageNode) -> Option<&str> {
   match &node.kind {
      PageKind::Button { label, .. } => Some(label.as_str()),
      _ => None,
   }
}
