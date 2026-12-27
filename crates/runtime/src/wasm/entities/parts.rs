use serde_json::Value as Json;
use wasmtime::component::Resource;

use super::{
   Body,
   Entity,
   Hop,
   flags,
   snowflake,
   text,
};
use crate::wasm::{
   Guest,
   bindings::velacord::plugin::entities::{
      self,
      AttachmentFlags,
      EditError,
   },
};

macro_rules! reads {
   ($($method:ident = $read:ident $name:literal -> $kind:ty;)*) => {
      $(fn $method(&mut self, this: Resource<Entity>) -> Option<$kind> {
         self.peek(&this, $name, $read)
      })*
   };
}

macro_rules! goes {
   ($kind:ty) => {
      fn drop(&mut self, this: Resource<$kind>) -> wasmtime::Result<()> {
         self.table.delete(this)?;
         Ok(())
      }
   };
}

pub(super) use goes;
pub(super) use reads;

impl entities::Host for Guest {}

impl entities::HostUser for Guest {
   reads! {
      id = snowflake "id" -> u64;
      username = text "username" -> String;
   }

   fn bot(&mut self, user: Resource<Entity>) -> bool {
      self.peek(&user, "bot", Json::as_bool) == Some(true)
   }

   goes!(Entity);
}

impl entities::HostChannel for Guest {
   reads! {
      id = snowflake "id" -> u64;
   }

   fn nsfw(&mut self, channel: Resource<Entity>) -> bool {
      self.peek(&channel, "nsfw", Json::as_bool) == Some(true)
   }

   goes!(Entity);
}

impl entities::HostMedia for Guest {
   reads! {
      url = text "url" -> String;
      proxy_url = text "proxy_url" -> String;
   }

   goes!(Entity);
}

impl entities::HostEmbed for Guest {
   reads! {
      kind = text "type" -> String;
      url = text "url" -> String;
      title = text "title" -> String;
   }

   fn set_title(&mut self, embed: Resource<Entity>, title: String) -> Result<(), EditError> {
      self.put(&embed, "title", title)
   }

   fn image(&mut self, embed: Resource<Entity>) -> Option<Resource<Entity>> {
      self.part(&embed, "image")
   }

   fn video(&mut self, embed: Resource<Entity>) -> Option<Resource<Entity>> {
      self.part(&embed, "video")
   }

   fn thumbnail(&mut self, embed: Resource<Entity>) -> Option<Resource<Entity>> {
      self.part(&embed, "thumbnail")
   }

   fn set_thumbnail(&mut self, embed: Resource<Entity>, url: String) -> Result<bool, EditError> {
      let shown = self.peek(&embed, "thumbnail", |json| Some(json.is_object()));
      let (Some(true), Some(embed)) = (shown, self.view(&embed)) else {
         return Ok(false);
      };
      embed.below([Hop::field("thumbnail")]).edit(|json| {
         let thumbnail = json.as_object_mut()?;
         for name in ["url", "proxy_url"] {
            thumbnail.insert(name.to_owned(), Json::from(url.as_str()));
         }
         Some(true)
      })
   }

   goes!(Entity);
}

impl entities::HostAttachment for Guest {
   reads! {
      id = snowflake "id" -> u64;
      filename = text "filename" -> String;
      uploaded_filename = text "uploaded_filename" -> String;
      title = text "title" -> String;
      content_type = text "content_type" -> String;
      url = text "url" -> String;
      proxy_url = text "proxy_url" -> String;
   }

   fn set_filename(&mut self, attachment: Resource<Entity>, name: String) -> Result<(), EditError> {
      self.put(&attachment, "filename", name)
   }

   fn clear_title(&mut self, attachment: Resource<Entity>) -> Result<(), EditError> {
      self.change(&attachment, |fields| drop(fields.remove("title")))
   }

   fn flags(&mut self, attachment: Resource<Entity>) -> AttachmentFlags {
      flags::ATTACHMENT.read(self.flag_number(&attachment))
   }

   fn set_flags(
      &mut self,
      attachment: Resource<Entity>,
      value: AttachmentFlags,
   ) -> Result<(), EditError> {
      let number = flags::ATTACHMENT.write(self.flag_number(&attachment), value);
      self.put(&attachment, "flags", number)
   }

   goes!(Entity);
}

impl Guest {
   pub(super) fn flag_number(&self, entity: &Resource<Entity>) -> u64 {
      self.peek(entity, "flags", Json::as_u64).unwrap_or(0)
   }

   fn body<R>(&self, body: &Resource<Body>, read: impl FnOnce(&Body) -> R) -> Option<R> {
      self.table.get(body).ok().map(read)
   }
}

impl entities::HostBody for Guest {
   fn messages(&mut self, body: Resource<Body>) -> Vec<Resource<Entity>> {
      let messages = self.body(&body, |body| body.root.messages());
      self.hand_out(messages.into_iter().flatten())
   }

   fn uploads(&mut self, body: Resource<Body>) -> Vec<Resource<Entity>> {
      let files = self.body(&body, |body| body.root.list("files"));
      self.hand_out(files.into_iter().flatten())
   }

   fn text(&mut self, body: Resource<Body>) -> Option<String> {
      self.body(&body, |body| {
         str::from_utf8(&body.bytes).ok().map(str::to_owned)
      })?
   }

   fn json(&mut self, body: Resource<Body>) -> Option<Resource<Entity>> {
      let root = self.body(&body, |body| body.json.then(|| body.root.clone()))??;
      self.table.push(root).ok()
   }

   goes!(Body);
}
