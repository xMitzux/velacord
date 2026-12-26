use std::sync::{
   Mutex,
   Weak,
   atomic::{
      AtomicU64,
      AtomicUsize,
      Ordering,
   },
};

use wasmtime::component::Resource;

use crate::{
   Decoration,
   Glyph,
   Piece,
   Rendered,
   WasmDecorator,
   wasm::{
      Guest,
      bindings::velacord::plugin::ui,
      lock,
      session::Session,
   },
};

struct Registration {
   decorator: WasmDecorator,
   session:   Weak<Session>,
   tag:       u32,
}

static REGISTRATIONS: Mutex<Vec<Registration>> = Mutex::new(Vec::new());
static COUNTS: [AtomicUsize; 14] = [const { AtomicUsize::new(0) }; 14];

const fn slot(decoration: Decoration) -> usize {
   match decoration {
      Decoration::MessageContent => 0,
      Decoration::MessageHeader => 1,
      Decoration::MemberName => 2,
      Decoration::AuthorName => 3,
      Decoration::ChannelStart => 4,
      Decoration::ChannelEnd => 5,
      Decoration::ServerTooltip => 6,
      Decoration::ProfileSection => 7,
      Decoration::MessageContentMarkup => 8,
      Decoration::MessageText => 9,
      Decoration::MentionName => 10,
      Decoration::ReactionFaces => 11,
      Decoration::AuthorRole => 12,
      Decoration::MessageContentAbove => 13,
   }
}

#[must_use]
pub fn named(name: &str) -> Option<Decoration> {
   Some(match name {
      "message-content" => Decoration::MessageContent,
      "message-content-markup" => Decoration::MessageContentMarkup,
      "message-content-above" => Decoration::MessageContentAbove,
      "message-header" => Decoration::MessageHeader,
      "message-text" => Decoration::MessageText,
      "member-name" => Decoration::MemberName,
      "author-name" => Decoration::AuthorName,
      "author-role" => Decoration::AuthorRole,
      "channel-start" => Decoration::ChannelStart,
      "channel-end" => Decoration::ChannelEnd,
      "server-tooltip" => Decoration::ServerTooltip,
      "mention-name" => Decoration::MentionName,
      "reaction-faces" => Decoration::ReactionFaces,
      _ => return None,
   })
}

pub struct Decorator(WasmDecorator);

impl Drop for Decorator {
   fn drop(&mut self) {
      lock(&REGISTRATIONS).retain(|registration| registration.decorator.id != self.0.id);
      COUNTS[slot(self.0.decoration)].fetch_sub(1, Ordering::AcqRel);
      if let Some(platform) = crate::platform() {
         platform.decorator_removed(&self.0);
      }
   }
}

impl Guest {
   pub(crate) fn add_decorator(
      &mut self,
      tag: u32,
      decoration: Decoration,
      priority: i32,
      title: String,
   ) -> Result<Resource<Decorator>, ui::UiError> {
      static NEXT: AtomicU64 = AtomicU64::new(1);
      let id = NEXT.fetch_add(1, Ordering::Relaxed);
      let decorator = WasmDecorator {
         id,
         plugin: self.plugin.name.clone(),
         decoration,
         priority,
         title,
      };
      let resource = self
         .table
         .push(Decorator(decorator.clone()))
         .map_err(|_| ui::UiError::Failed)?;
      COUNTS[slot(decorator.decoration)].fetch_add(1, Ordering::AcqRel);
      lock(&REGISTRATIONS).push(Registration {
         decorator: decorator.clone(),
         session: self.session.clone(),
         tag,
      });
      if let Some(platform) = crate::platform() {
         platform.decorator_added(&decorator);
      }
      Ok(resource)
   }
}

impl ui::HostDecorator for Guest {
   fn invalidate(&mut self, decorator: Resource<Decorator>, id: Option<u64>) {
      if let Ok(decorator) = self.table.get(&decorator)
         && let Some(platform) = crate::platform()
      {
         platform.redecorate(&decorator.0, id);
      }
   }

   fn drop(&mut self, decorator: Resource<Decorator>) -> wasmtime::Result<()> {
      self.table.delete(decorator)?;
      Ok(())
   }
}

#[must_use]
pub fn active(decoration: Decoration) -> bool {
   COUNTS[slot(decoration)].load(Ordering::Acquire) > 0
}

#[must_use]
#[expect(
   clippy::needless_collect,
   reason = "plugins may register or drop decorators, so the lock goes before calling them"
)]
pub fn render(decoration: Decoration, id: u64) -> Vec<Rendered> {
   render_tried(decoration, id).0
}

#[must_use]
pub fn render_tried(decoration: Decoration, id: u64) -> (Vec<Rendered>, bool) {
   let decorators = lock(&REGISTRATIONS)
      .iter()
      .filter(|registration| registration.decorator.decoration == decoration)
      .map(|registration| registration.decorator.id)
      .collect::<Vec<_>>();
   let mut missed = false;
   let mut drawn = Vec::new();
   for decorator in decorators {
      match attempt(decorator, id) {
         Some(rendered) => drawn.extend(rendered),
         None => missed = true,
      }
   }
   drawn.sort_by_key(|rendered| rendered.priority);
   (drawn, missed)
}

#[must_use]
pub fn render_one(decorator: u64, id: u64) -> Option<Rendered> {
   attempt(decorator, id).flatten()
}

fn attempt(decorator: u64, id: u64) -> Option<Option<Rendered>> {
   let (session, tag, priority, decoration) = lock(&REGISTRATIONS)
      .iter()
      .find(|registration| registration.decorator.id == decorator)
      .map(|registration| {
         (
            registration.session.clone(),
            registration.tag,
            registration.decorator.priority,
            registration.decorator.decoration,
         )
      })?;
   let colors_only = decoration == Decoration::MentionName;
   let Some(session) = session.upgrade() else {
      return Some(None);
   };
   let Some(rendered) = session.blocking(async |accessor, exports| {
      match exports.ui.as_ref() {
         Some(handler) => handler.call_render(accessor, tag, id).await,
         None => Ok(None),
      }
   }) else {
      return None;
   };
   let Some(rendered) = rendered else {
      return Some(None);
   };
   let pieces = rendered
      .pieces
      .into_iter()
      .map(|piece| {
         Piece {
            text:  piece.text,
            color: piece.color,
            icons: piece.icons.into_iter().map(Glyph::from).collect(),
         }
      })
      .filter(|piece| {
         !piece.text.is_empty()
            || !piece.icons.is_empty()
            || (colors_only && rendered.tint.is_some() && piece.color.is_some())
      })
      .collect::<Vec<_>>();
   Some((!pieces.is_empty() || rendered.tint.is_some()).then_some(Rendered {
      priority,
      pieces,
      tint: rendered.tint,
   }))
}

const TIP_MARK: &str = "#velacord-tip=";
const TIP_MAX: usize = 300;

fn split_tip(uri: Option<String>) -> (Option<String>, Option<String>) {
   let Some(uri) = uri else {
      return (None, None);
   };
   let Some((image, tip)) = uri.split_once(TIP_MARK) else {
      return (Some(uri), None);
   };
   let tip = tip.trim();
   let tip = &tip[..tip.floor_char_boundary(TIP_MAX)];
   let image = image.trim();
   (
      (!image.is_empty()).then(|| image.to_owned()),
      (!tip.is_empty()).then(|| tip.to_owned()),
   )
}

impl From<ui::Glyph> for Glyph {
   fn from(glyph: ui::Glyph) -> Self {
      let (frames, frame_ms) = match glyph.art {
         ui::GlyphArt::Svg(svg) => (vec![svg], 100),
         ui::GlyphArt::Frames(frames) => (frames.svgs, frames.frame_ms),
      };
      let (uri, tip) = split_tip(glyph.uri);
      Self {
         frames,
         frame_ms,
         color: glyph.color,
         uri,
         tip,
      }
   }
}

#[cfg(test)]
mod tests {
   use super::split_tip;

   #[test]
   fn tips_come_off_the_image_uri() {
      assert_eq!(split_tip(None), (None, None));
      assert_eq!(
         split_tip(Some("data:image/png;base64,AAAA".to_owned())),
         (Some("data:image/png;base64,AAAA".to_owned()), None)
      );
      assert_eq!(
         split_tip(Some("data:image/png;base64,AAAA#velacord-tip=Velacord Owner".to_owned())),
         (
            Some("data:image/png;base64,AAAA".to_owned()),
            Some("Velacord Owner".to_owned())
         )
      );
      assert_eq!(
         split_tip(Some("#velacord-tip=Only words".to_owned())),
         (None, Some("Only words".to_owned()))
      );
      assert_eq!(
         split_tip(Some("https://x.dev/a.png#velacord-tip=  ".to_owned())),
         (Some("https://x.dev/a.png".to_owned()), None)
      );
   }
}
