mod clock;
use std::{
   cell::RefCell,
   collections::VecDeque,
};

use velacord_sdk::{
   Spot,
   Tree,
   app,
   build,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   screen::{
      self,
      Shown,
   },
   store,
   view::{
      ButtonLook,
      Gap,
      Lettering,
      Node,
      Touch,
   },
   wording,
};

const PLUGIN: &str = "gif-history";
const KEY: &str = "gifs";
const COMMAND: u32 = 1;
const PAGE_ROOT: u32 = 2;
const CLEAR: u32 = 3;
const SAVE: u32 = 4;
const CREATED: u32 = 5;
const UPDATED: u32 = 6;
const INSERT_BASE: u32 = 10_000;
const COPY_BASE: u32 = 20_000;
const REMOVE_BASE: u32 = 30_000;
const MOST_KEPT: usize = 120;
const SEEN_MESSAGES: usize = 300;
const SAVE_DELAY_MS: u32 = 4000;

#[derive(Clone)]
struct Gif {
   url:     String,
   preview: String,
   width:   u32,
   height:  u32,
   uses:    u32,
   last:    u64,
}

#[derive(Default)]
struct State {
   gifs:    Vec<Gif>,
   loaded:  bool,
   dirty:   bool,
   saving:  bool,
   counted: VecDeque<(u64, String)>,
   mine:    VecDeque<u64>,
   hooks:   Vec<Listener>,
   command: Option<Command>,
   page:    Option<(Shown, Node)>,
   shown:   Vec<String>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn quoted(text: &str) -> String {
   let mut out = String::from("\"");
   let mut rest = text;
   while let Some(at) = rest.find(|letter: char| letter < ' ' || matches!(letter, '"' | '\\')) {
      let (plain, special) = rest.split_at(at);
      out += plain;
      out += &match special.as_bytes()[0] {
         byte @ (b'"' | b'\\') => format!("\\{}", char::from(byte)),
         _ => " ".to_owned(),
      };
      rest = &special[1..];
   }
   out + rest + "\""
}

fn load() -> Vec<Gif> {
   let Some(list) = store::load::<Tree>(KEY) else {
      return Vec::new();
   };
   list
      .items()
      .iter()
      .filter_map(|item| {
         let number = |key: &str| item.field(key).and_then(|value| value.as_id()).unwrap_or(0);
         Some(Gif {
            url:     item.text("url")?,
            preview: item.text("preview").unwrap_or_default(),
            width:   u32::try_from(number("width")).unwrap_or(0),
            height:  u32::try_from(number("height")).unwrap_or(0),
            uses:    u32::try_from(number("uses")).unwrap_or(1).max(1),
            last:    number("last"),
         })
      })
      .collect()
}

fn encode(gifs: &[Gif]) -> String {
   let items = gifs
      .iter()
      .map(|gif| {
         format!(
            "{{\"url\":{},\"preview\":{},\"width\":{},\"height\":{},\"uses\":{},\"last\":{}}}",
            quoted(&gif.url),
            quoted(&gif.preview),
            gif.width,
            gif.height,
            gif.uses,
            gif.last
         )
      })
      .collect::<Vec<_>>();
   format!("[{}]", items.join(","))
}

fn ensure_loaded() {
   STATE.with_borrow_mut(|state| {
      if !state.loaded {
         state.gifs = load();
         state.loaded = true;
      }
   });
}

fn schedule_save() {
   let start = STATE.with_borrow_mut(|state| {
      state.dirty = true;
      !std::mem::replace(&mut state.saving, true)
   });
   if start {
      app::later(SAVE, 0);
   }
}

fn save_now() {
   let text = STATE.with_borrow_mut(|state| {
      state.dirty = false;
      encode(&state.gifs)
   });
   if let Err(err) = store::write(KEY, &text) {
      app::warn(&format!("{PLUGIN}: saving: {err:?}"));
      screen::toast("Couldn't save your GIF history");
   }
}

fn number(value: &Tree, key: &str) -> u32 {
   value
      .field(key)
      .and_then(|number| number.as_id())
      .and_then(|number| u32::try_from(number).ok())
      .unwrap_or(0)
}

fn text(value: &Tree, key: &str) -> Option<String> {
   value.field(key)?.as_text().filter(|text| !text.is_empty())
}

fn gifs_in(message: &Tree) -> Vec<Gif> {
   let mut found = Vec::new();
   for embed in message.list("embeds") {
      if text(&embed, "type").as_deref() != Some("gifv") {
         continue;
      }
      let Some(url) = text(&embed, "url") else {
         continue;
      };
      let picture = embed.at("thumbnail");
      let preview = picture
         .as_ref()
         .and_then(|picture| text(picture, "proxy_url").or_else(|| text(picture, "url")))
         .unwrap_or_default();
      let (width, height) = picture.as_ref().map_or((0, 0), |picture| {
         (number(picture, "width"), number(picture, "height"))
      });
      found.push(Gif {
         url,
         preview,
         width,
         height,
         uses: 1,
         last: 0,
      });
   }
   for attachment in message.list("attachments") {
      let content_type = text(&attachment, "content_type").unwrap_or_default();
      let name = text(&attachment, "filename")
         .unwrap_or_default()
         .to_ascii_lowercase();
      if content_type != "image/gif" && !name.ends_with(".gif") {
         continue;
      }
      let Some(url) = text(&attachment, "url") else {
         continue;
      };
      found.push(Gif {
         preview: text(&attachment, "proxy_url").unwrap_or_else(|| url.clone()),
         url,
         width: number(&attachment, "width"),
         height: number(&attachment, "height"),
         uses: 1,
         last: 0,
      });
   }
   found
}

fn record(message: &Tree) {
   let me = app::me();
   let author = message
      .at("author")
      .and_then(|author| author.at("id"))
      .and_then(|id| {
         id.as_id()
            .or_else(|| id.as_text().and_then(|text| text.parse().ok()))
      });
   let Some(id) = message.at("id").and_then(|id| {
      id.as_id()
         .or_else(|| id.as_text().and_then(|text| text.parse().ok()))
   }) else {
      return;
   };
   let own = me.is_some() && author == me;
   let known = STATE.with_borrow_mut(|state| {
      if own && !state.mine.contains(&id) {
         state.mine.push_back(id);
         while state.mine.len() > SEEN_MESSAGES {
            state.mine.pop_front();
         }
      }
      state.mine.contains(&id)
   });
   if !(own || (author.is_none() && known)) {
      return;
   }
   let found = gifs_in(message);
   if found.is_empty() {
      return;
   }
   ensure_loaded();
   let at = app::clock();
   let changed = STATE.with_borrow_mut(|state| {
      let mut changed = false;
      for gif in found {
         let fresh = !state
            .counted
            .iter()
            .any(|(message, url)| *message == id && *url == gif.url);
         if let Some(known) = state.gifs.iter_mut().find(|known| known.url == gif.url) {
            if known.preview.is_empty() && !gif.preview.is_empty() {
               known.preview = gif.preview.clone();
               known.width = gif.width;
               known.height = gif.height;
               changed = true;
            }
            if fresh {
               known.uses = known.uses.saturating_add(1);
               known.last = at;
               changed = true;
            }
         } else {
            state.gifs.push(Gif {
               last: at,
               ..gif.clone()
            });
            changed = true;
         }
         if fresh {
            state.counted.push_back((id, gif.url));
            while state.counted.len() > SEEN_MESSAGES {
               state.counted.pop_front();
            }
         }
      }
      state.gifs.sort_by(|left, right| right.last.cmp(&left.last));
      state.gifs.truncate(MOST_KEPT);
      changed
   });
   if changed {
      schedule_save();
   }
}

fn build(gifs: &[Gif]) -> Option<Node> {
   let root = build::column(PAGE_ROOT, Gap::Medium)?;
   let body = build::scroll()?;
   let column = build::column(0, Gap::Medium)?;
   let total: u32 = gifs.iter().map(|gif| gif.uses).sum();
   let stats = build::row(0, Gap::Small)?;
   build::add(
      &stats,
      build::stat("GIFs", &gifs.len().to_string(), None, None),
   );
   build::add(
      &stats,
      build::stat(
         "Times sent",
         &total.to_string(),
         Some("Since you turned this on"),
         None,
      ),
   );
   build::add(&column, Some(stats));
   let actions = build::row(0, Gap::Small)?;
   build::add(
      &actions,
      build::button(CLEAR, "Clear GIF history", ButtonLook::Danger),
   );
   build::add(&column, Some(actions));
   let grid = build::grid(4)?;
   for (index, gif) in gifs.iter().enumerate() {
      let cell = build::column(0, Gap::Tiny)?;
      let (width, height) = build::fit(gif.width, gif.height, 170, 130);
      if gif.preview.is_empty() {
         build::add(
            &cell,
            build::text(&wording::clip(&gif.url, 40), Lettering::Quiet),
         );
      } else {
         build::add(&cell, build::picture(&gif.preview, width, height));
      }
      let used = if gif.uses == 1 {
         "Sent once".to_owned()
      } else {
         format!("Sent {} times", gif.uses)
      };
      build::add(
         &cell,
         build::text(
            &format!("{used} · {}", clock::short(gif.last)),
            Lettering::Quiet,
         ),
      );
      let tools = build::row(0, Gap::Tiny)?;
      let offset = u32::try_from(index).ok()?;
      build::add(
         &tools,
         build::button(INSERT_BASE + offset, "Put in message box", ButtonLook::Bare),
      );
      build::add(
         &tools,
         build::symbol(COPY_BASE + offset, "Copy link", "Link"),
      );
      build::add(
         &tools,
         build::symbol(REMOVE_BASE + offset, "Remove from history", "Trash"),
      );
      cell.put(&tools, None);
      grid.put(&cell, None);
   }
   column.put(&grid, None);
   body.put(&column, None);
   root.put(&body, None);
   Some(root)
}

fn open() {
   ensure_loaded();
   let gifs = STATE.with_borrow(|state| state.gifs.clone());
   if gifs.is_empty() {
      screen::toast("No GIFs yet. Send one and it shows up here");
      return;
   }
   STATE.with_borrow_mut(|state| state.page = None);
   let Some(root) = build(&gifs) else {
      screen::toast("Your GIF history could not be opened");
      return;
   };
   match screen::open_page("Your recent GIFs", &root) {
      Ok(mounted) => {
         STATE.with_borrow_mut(|state| {
            state.shown = gifs.iter().map(|gif| gif.url.clone()).collect();
            state.page = Some((mounted, root));
         })
      },
      Err(err) => {
         app::warn(&format!("{PLUGIN}: page: {}", err.name()));
         screen::toast("Your GIF history could not be opened");
      },
   }
}

fn shown_url(tag: u32, base: u32) -> Option<String> {
   STATE.with_borrow(|state| state.shown.get(usize::try_from(tag - base).ok()?).cloned())
}

struct GifHistory;

#[velacord_sdk::plugin(
   description: "Remembers the GIFs you send and shows them again with /recentgifs, ready to put back in the message box",
   warning: "Saves links to the last 120 GIFs you send on this PC",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for GifHistory {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for (tag, event) in [
         (CREATED, events::Event::MessageCreate),
         (UPDATED, events::Event::MessageUpdate),
      ] {
         match events::listen(tag, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => app::note(&format!("{PLUGIN}: no {}: {err:?}", event.name())),
         }
      }
      let command = commands::add(
         COMMAND,
         "recentgifs",
         "Show the GIFs you sent recently",
         None,
         &Form::Words,
      )
      .map_err(|err| format!("no /recentgifs command: {}", err.name()))?;
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = Some(command);
      });
      Ok(())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      record(payload);
   }

   async fn later(tag: u32, _id: u64) {
      if tag != SAVE {
         return;
      }
      loop {
         app::sleep(SAVE_DELAY_MS).await;
         save_now();
         let again = STATE.with_borrow_mut(|state| {
            if state.dirty {
               true
            } else {
               state.saving = false;
               false
            }
         });
         if !again {
            break;
         }
      }
   }

   async fn run(_tag: u32, _call: Call) -> commands::Answer {
      open();
      commands::Answer::Nothing
   }

   async fn touched(tag: u32, event: Touch, _place: Spot) {
      if !matches!(event, Touch::Pressed) {
         if tag == PAGE_ROOT && matches!(event, Touch::Closed) {
            STATE.with_borrow_mut(|state| state.page = None);
         }
         return;
      }
      match tag {
         CLEAR => {
            STATE.with_borrow_mut(|state| {
               state.gifs.clear();
               state.shown.clear();
               state.page = None;
            });
            save_now();
            screen::toast("GIF history cleared");
         },
         tag if tag >= REMOVE_BASE => {
            match shown_url(tag, REMOVE_BASE) {
               Some(url) => {
                  let left = STATE.with_borrow_mut(|state| {
                     state.gifs.retain(|gif| gif.url != url);
                     state.gifs.len()
                  });
                  save_now();
                  screen::toast("Removed from your GIF history");
                  if left == 0 {
                     STATE.with_borrow_mut(|state| state.page = None);
                  } else {
                     open();
                  }
               },
               None => screen::toast("That GIF is no longer listed"),
            }
         },
         tag if tag >= COPY_BASE => {
            match shown_url(tag, COPY_BASE) {
               Some(url) => {
                  screen::copy(&url);
                  screen::toast("Link copied");
               },
               None => screen::toast("That GIF is no longer listed"),
            }
         },
         tag if tag >= INSERT_BASE => {
            match shown_url(tag, INSERT_BASE) {
               Some(url) => {
                  match screen::write(&format!("{url} ")) {
                     Ok(()) => screen::toast("Put in the message box"),
                     Err(_) => {
                        screen::copy(&url);
                        screen::toast("Couldn't reach the message box, so the link was copied");
                     },
                  }
               },
               None => screen::toast("That GIF is no longer listed"),
            }
         },
         _ => {},
      }
   }
}
