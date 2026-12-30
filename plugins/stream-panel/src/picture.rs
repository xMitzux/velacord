mod shrink;

use velacord_sdk::{
   app,
   coding,
   looks::{
      self,
      LookTrouble,
   },
   rest::{
      self,
      Method,
   },
   screen,
   store,
   web::{
      self,
      WebTrouble,
   },
};

const PICKED: &str = "background-";
const READY: &str = "picture-";
const UNREADABLE: &str = "This picture couldn't be used. Try a JPG, PNG or WebP";
const NOT_FROM_A_LINK: &str =
   "Only links to JPG or PNG pictures work. Save other pictures and choose them from your PC";

fn name_for(bytes: &[u8]) -> String {
   let mark = bytes.iter().fold(0xCBF2_9CE4_8422_2325_u64, |mark, byte| {
      (mark ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01B3)
   });
   format!("{READY}{mark:016x}.jpg")
}

fn data(bytes: &[u8]) -> String {
   format!("data:image/jpeg;base64,{}", coding::base64(bytes))
}

fn keep(bytes: &[u8], unreadable: &'static str) -> Result<String, &'static str> {
   let ready = shrink::small(bytes).map_err(|why| {
      app::warn(&format!("stream-panel: picture: {why}"));
      unreadable
   })?;
   let name = name_for(&ready);
   store::save_file(&name, &ready).map_err(|err| {
      app::warn(&format!("stream-panel: saving: {}", err.name()));
      "The picture couldn't be saved"
   })?;
   Ok(name)
}

fn told(kept: Result<String, &str>) -> Option<String> {
   kept.inspect_err(|why| screen::toast(why)).ok()
}

pub fn open(file: &str) -> Option<String> {
   Some(data(&store::open_file(file)?))
}

pub async fn from_pc() -> Option<String> {
   match looks::pick_picture().await {
      Ok(Some(file)) => {
         let kept = store::open_file(&file)
            .ok_or(UNREADABLE)
            .and_then(|bytes| keep(&bytes, UNREADABLE));
         store::delete_file(&file);
         told(kept)
      },
      Ok(None) => None,
      Err(LookTrouble::Failed(why)) => {
         app::warn(&format!("stream-panel: picture: {why}"));
         told(Err(UNREADABLE))
      },
      Err(LookTrouble::OtherSystem) => {
         told(Err("Pictures from your PC only work in the desktop app"))
      },
   }
}

async fn download(link: &str) -> Result<Vec<u8>, &'static str> {
   if !link.starts_with("https://") {
      return Err("The link has to start with https://");
   }
   let request = web::Request::get(link)
      .with("Accept", "image/jpeg, image/png")
      .with("User-Agent", "Velacord");
   let answer = web::fetch(request).await.map_err(|trouble| {
      app::warn(&format!("stream-panel: link: {}", trouble.reason()));
      match trouble {
         WebTrouble::TooBig => "That picture is too big",
         _ => "That link couldn't be loaded",
      }
   })?;
   if answer.status != 200 {
      app::warn(&format!("stream-panel: link: status {}", answer.status));
      return Err("That link couldn't be loaded");
   }
   Ok(answer.body)
}

pub async fn from_link(link: &str) -> Option<String> {
   let kept = download(link)
      .await
      .and_then(|bytes| keep(&bytes, NOT_FROM_A_LINK));
   told(kept)
}

pub fn tidy(used: &[&str]) {
   for file in store::files() {
      let ours = file.starts_with(PICKED) || file.starts_with(READY);
      if ours && !used.contains(&file.as_str()) {
         store::delete_file(&file);
      }
   }
}

pub async fn send(stream: &str, file: &str) {
   let Some(picture) = open(file) else {
      app::warn("stream-panel: the picture is gone");
      return;
   };
   let path = format!("/streams/{stream}/preview");
   let body = format!("{{\"thumbnail\":\"{picture}\"}}");
   if let Err(why) = rest::finish(Method::Post, path, Some(body)).await {
      app::warn(&format!("stream-panel: sending the picture: {why}"));
      screen::toast("Discord didn't take the new picture yet. It gets it again within 5 minutes");
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn other_bytes_get_another_name() {
      let name = name_for(&[1, 2, 3]);
      assert_eq!(name, name_for(&[1, 2, 3]));
      assert_ne!(name, name_for(&[1, 2, 4]));
      assert_eq!(data(&[0xFF, 0xD8, 0xFF]), "data:image/jpeg;base64,/9j/");
   }
}
