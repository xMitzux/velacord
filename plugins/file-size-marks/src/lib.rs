use velacord_sdk::{
   Hold,
   Tree,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   marks::{
      Drawing,
      Notes,
      Place,
   },
   past,
};

const HEADER: u32 = 1;
const CREATED: u32 = 2;
const MUTED: u32 = 0xFF94_9BA4;
const MB: f64 = 1_048_576.0;

velacord_sdk::options! {
   minimum = number(10.0),
      "Mark uploads bigger than",
      "In MB, counting all files of a message together. 0 marks every upload";
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Upload {
   files: u32,
   bytes: u64,
}

#[derive(Default)]
struct State {
   uploads: Notes<Upload>,
   least:   u64,
}

velacord_sdk::memory! {
   STATE: State;
}

fn apply(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.least = (options.minimum.clamp(0.0, 100_000.0) * MB) as u64;
      state.uploads.redraw(None);
   });
}

fn upload_of(message: &Tree) -> Option<Upload> {
   let attachments = message.at("attachments")?.items();
   if attachments.is_empty() {
      return None;
   }
   let bytes = attachments
      .iter()
      .filter_map(|attachment| attachment.id("size"))
      .sum();
   Some(Upload {
      files: u32::try_from(attachments.len()).unwrap_or(u32::MAX),
      bytes,
   })
}

fn size(bytes: u64) -> String {
   let mb = bytes as f64 / MB;
   if mb >= 1024.0 {
      format!("{:.1} GB", mb / 1024.0)
   } else if mb >= 10.0 {
      format!("{mb:.0} MB")
   } else if mb >= 1.0 {
      format!("{mb:.1} MB")
   } else {
      format!("{:.0} KB", (bytes as f64 / 1024.0).max(1.0))
   }
}

fn note(id: u64, upload: Option<Upload>) {
   STATE.with_borrow_mut(|state| state.uploads.set(id, upload));
}

struct FileSizeMarks;

#[velacord_sdk::plugin(
   options: Options,
   description: "Shows the size of big uploads next to the author's name, like 2 files · 48 MB, before you open or download them",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FileSizeMarks {
   async fn start() -> Result<(), String> {
      STATE.with_borrow_mut(|state| state.uploads.draws_at(HEADER, Place::MessageHeader, 1))?;
      let all = Only::ALL;
      events::listen(CREATED, Event::MessageCreate, all).offer("no new messages");
      apply(&Options::load());
      Ok(())
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      let upload = STATE.with_borrow_mut(|state| {
         let least = state.least.max(1);
         state
            .uploads
            .of(id, HEADER)
            .copied()
            .filter(|upload| upload.bytes >= least)
      })?;
      let mut text = size(upload.bytes);
      if upload.files > 1 {
         text = format!("{} files · {text}", upload.files);
      }
      Some(Drawing::words(text, MUTED))
   }

   async fn later(_tag: u32, id: u64) {
      let message = past::message(id).await;
      note(id, message.as_ref().and_then(upload_of));
   }

   async fn heard(_tag: u32, message: &Heard) {
      if let Some(id) = message.id("id") {
         note(id, upload_of(message));
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
