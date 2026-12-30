use velacord_sdk::{
   Message,
   menus,
   menus::{
      Menu,
      Row,
   },
   screen,
};

velacord_sdk::options! {
   include_embeds = switch(off),
      "Include pictures and videos from link previews",
      "Also copy the picture or video links of previews under the message";
}

velacord_sdk::memory! {
   INCLUDE_EMBEDS: Option<bool>;
}

fn include_embeds() -> bool {
   INCLUDE_EMBEDS
      .with_borrow_mut(|cached| *cached.get_or_insert_with(|| Options::load().include_embeds))
}

fn links(message: &Message) -> Vec<String> {
   let mut found = message
      .list("attachments")
      .iter()
      .filter_map(|attachment| attachment.text("url"))
      .collect::<Vec<_>>();
   if include_embeds() {
      for embed in message.list("embeds") {
         for media in [embed.at("image"), embed.at("video")].into_iter().flatten() {
            if let Some(url) = media.text("url")
               && !found.contains(&url)
            {
               found.push(url);
            }
         }
      }
   }
   found
}

struct CopyAttachmentLinks;

#[velacord_sdk::plugin(
   options: Options,
   description: "Copies the links of every file in a message at once",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for CopyAttachmentLinks {
   async fn start() -> Result<(), String> {
      menus::keep(
         0u32,
         Menu::Message,
         Row::new("Copy file links", "Link").asking(),
      )?;
      Ok(())
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      !links(message).is_empty()
   }

   async fn message_chosen(_tag: u32, _child: Option<u32>, message: &Message) {
      let found = links(message);
      match found.len() {
         0 => screen::toast("This message has no files to copy"),
         1 => {
            screen::copy(&found[0]);
            screen::toast("File link copied");
         },
         count => {
            screen::copy(&found.join("\n"));
            screen::toast(&format!("{count} file links copied"));
         },
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      INCLUDE_EMBEDS.set(Some(options.include_embeds));
   }
}
