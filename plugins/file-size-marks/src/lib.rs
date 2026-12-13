use std::{
   cell::RefCell,
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
};

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::defer,
   json::Value,
   log::{
      Level,
      write,
   },
   stores::find_message,
   ui::{
      Decorator,
      Piece,
      Rendered,
      decorate,
   },
};
use velacord_sdk::{
   Decoration,
   Event,
};

const PLUGIN: &str = "file-size-marks";
const HEADER: u32 = 1;
const CREATED: u32 = 2;
const KEPT: usize = 8192;
const MUTED: u32 = 0xFF94_9BA4;
const MB: f64 = 1_048_576.0;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "minimum",
      title = "Mark uploads bigger than",
      description = "In MB, counting all files of a message together. 0 marks every upload",
      default = 10.0
   )]
   minimum: f64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Upload {
   files: u32,
   bytes: u64,
}

#[derive(Default)]
struct State {
   uploads:   HashMap<u64, Option<Upload>>,
   order:     VecDeque<u64>,
   pending:   HashSet<u64>,
   least:     u64,
   decorator: Option<Decorator>,
   hooks:     Vec<Subscription>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn id_of(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value.unsigned().or_else(|| value.text()?.parse().ok())
}

fn apply(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.least = (options.minimum.clamp(0.0, 100_000.0) * MB) as u64;
      if let Some(decorator) = &state.decorator {
         decorator.invalidate(None);
      }
   });
}

fn upload_of(message: &Value) -> Option<Upload> {
   let attachments = message.get("attachments")?.items();
   if attachments.is_empty() {
      return None;
   }
   let bytes = attachments
      .iter()
      .filter_map(|attachment| attachment.get("size")?.unsigned())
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

fn remember(id: u64, upload: Option<Upload>) {
   STATE.with_borrow_mut(|state| {
      state.pending.remove(&id);
      let before = state.uploads.insert(id, upload);
      if before.is_none() {
         state.order.push_back(id);
      }
      while state.order.len() > KEPT {
         if let Some(old) = state.order.pop_front() {
            state.uploads.remove(&old);
         }
      }
      if before != Some(upload)
         && let Some(decorator) = &state.decorator
      {
         decorator.invalidate(Some(id));
      }
   });
}

struct FileSizeMarks;

#[velacord_sdk::plugin(
   grants: [gateway],
   settings: Options,
   description: "Shows the size of big uploads next to the author's name, like 2 files · 48 MB, before you open or download them",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FileSizeMarks {
   async fn init() -> Result<(), String> {
      let decorator = decorate(HEADER, Decoration::MessageHeader.name(), 1).map_err(|err| err.name().to_owned())?;
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = match subscribe(CREATED, Event::MessageCreate.name(), all) {
         Ok(hook) => vec![hook],
         Err(err) => {
            write(Level::Info, &format!("{PLUGIN}: no new messages: {err:?}"));
            Vec::new()
         },
      };
      STATE.with_borrow_mut(|state| {
         state.decorator = Some(decorator);
         state.hooks = hooks;
      });
      apply(&Options::load());
      Ok(())
   }

   fn render(_tag: u32, id: u64) -> Option<Rendered> {
      STATE.with_borrow_mut(|state| match state.uploads.get(&id) {
         Some(Some(upload)) if upload.bytes > 0 && upload.bytes >= state.least => {
            let text = if upload.files == 1 {
               size(upload.bytes)
            } else {
               format!("{} files · {}", upload.files, size(upload.bytes))
            };
            Some(Rendered {
               pieces: vec![Piece {
                  text,
                  color: Some(MUTED),
                  icons: Vec::new(),
               }],
               tint:   None,
            })
         },
         Some(_) => None,
         None => {
            if state.pending.insert(id) {
               defer(HEADER, id);
            }
            None
         },
      })
   }

   async fn deferred(_tag: u32, id: u64) {
      let upload = find_message(id).await.and_then(|message| upload_of(&message.json()));
      remember(id, upload);
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let json = payload.json();
      if let Some(id) = id_of(json.get("id")) {
         remember(id, upload_of(&json));
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
