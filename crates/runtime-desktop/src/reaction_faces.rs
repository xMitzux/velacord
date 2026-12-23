use std::{
   cell::Cell,
   collections::HashMap,
   ffi::c_void,
   sync::{
      Arc,
      LazyLock,
      Mutex,
      OnceLock,
      PoisonError,
      mpsc,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::Decoration;
use phoenix_sigs::locate::reaction_pill::reaction_pill;

use crate::os::{
   DesktopOs,
   Os,
};

type RenderFn = unsafe extern "C" fn(usize, usize, usize) -> usize;
type ListFn = unsafe extern "C" fn(usize, usize) -> usize;
type BuildFn = unsafe extern "C" fn(usize, usize, usize, usize) -> usize;

const VARIANT_BEFORE_COUNT: usize = 56;
const CUSTOM_BEFORE_COUNT: usize = 48;
const NAME_BEFORE_COUNT: usize = 24;
const CUSTOM: u64 = 0x8000_0000_0000_0000;
const UNICODE: u64 = 0x8000_0000_0000_0001;
const SMALLEST_ID: u64 = 1 << 32;
const FACE_SIZE: f32 = 16.0;
const MOST_FACES: usize = 3;
const MAX_MESSAGES: usize = 2_000;
const MAX_NAME: usize = 64;
const SMOL_INLINE: u8 = 24;
const SMOL_STATIC: u8 = 24;
const PILLS: crate::redraw::Target = crate::redraw::Target::View(usize::MAX - 0x300);

#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
   Custom(u64),
   Unicode(String),
}

enum Entry {
   Pending,
   Ready(Vec<(Key, Vec<Arc<str>>)>),
}

static RENDER: OnceLock<RenderFn> = OnceLock::new();
static COUNT_AT: OnceLock<usize> = OnceLock::new();
static LIST: OnceLock<ListFn> = OnceLock::new();
static BUILDERS: [OnceLock<BuildFn>; 2] = [OnceLock::new(), OnceLock::new()];
static CACHE: LazyLock<Mutex<HashMap<u64, Entry>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static WORKER: OnceLock<mpsc::Sender<u64>> = OnceLock::new();

thread_local! {
   static PILL: Cell<Option<(u64, usize)>> = const { Cell::new(None) };
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let found = match crate::located::get("reaction_pill::pill", || reaction_pill(ix)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("reaction faces: {err}");
         return;
      },
   };
   let Some(list) = callee_at(image, found.inner) else {
      log::warn!("reaction faces: no call at {:#x}", found.inner);
      return;
   };
   if found.count < VARIANT_BEFORE_COUNT {
      log::warn!("reaction faces: no emoji before the count at +{:#x}", found.count);
      return;
   }
   let _ = COUNT_AT.set(found.count);
   let _ = LIST.set(unsafe { std::mem::transmute::<usize, ListFn>(list) });
   let Some(render) = (unsafe {
      crate::hook::<RenderFn>(
         image,
         found.render,
         render_detour as *const () as usize,
         "reaction faces: pill hook failed",
      )
   }) else {
      return;
   };
   let _ = RENDER.set(render);
   let detours = [
      build_detour::<0> as *const () as usize,
      build_detour::<1> as *const () as usize,
   ];
   for ((&builder, detour), slot) in found.builders.iter().zip(detours).zip(&BUILDERS) {
      if let Some(original) = unsafe {
         crate::hook::<BuildFn>(
            image,
            builder,
            detour,
            "reaction faces: builder hook failed",
         )
      } {
         let _ = slot.set(original);
      }
   }
   match unsafe { image.hook_call(found.inner, &[], inner_detour as *const () as usize) } {
      Ok(_) => {
         log::info!(
            "reaction faces: hooked @ {:#x}, inner @ {:#x}",
            found.render,
            found.inner
         )
      },
      Err(err) => log::warn!("reaction faces: inner hook failed: {err}"),
   }
}

fn callee_at(image: &Image<'_>, site: usize) -> Option<usize> {
   let code = image.read(site, 6).or_else(|| image.read(site, 5))?;
   phoenix_hook::x86::call_target(image, code, site).map(|(_, callee)| callee)
}

fn active() -> bool {
   phoenix_runtime::wasm_decorates(Decoration::ReactionFaces)
}

unsafe extern "C" fn build_detour<const AT: usize>(
   out: usize,
   data: usize,
   window: usize,
   cx: usize,
) -> usize {
   let build = *BUILDERS[AT].get().expect("a detour only runs once hooked");
   if window != 0 && active() {
      unsafe { crate::redraw::capture(PILLS, window as *mut c_void) };
   }
   unsafe { build(out, data, window, cx) }
}

fn redraw() {
   crate::redraw::invalidate_or_fallback(&[PILLS, crate::redraw::Target::Messages]);
}

unsafe extern "C" fn render_detour(message: usize, reaction: usize, props: usize) -> usize {
   let render = *RENDER.get().expect("a detour only runs once hooked");
   let id = message as u64;
   let pill = (active() && id >= SMALLEST_ID && reaction != 0).then_some((id, reaction));
   let before = PILL.replace(pill);
   let result = unsafe { render(message, reaction, props) };
   PILL.set(before);
   result
}

unsafe extern "C" fn inner_detour(node: usize, list: usize) -> usize {
   let original = *LIST.get().expect("a detour only runs once hooked");
   let node = unsafe { original(node, list) };
   let Some((message, reaction)) = PILL.take() else {
      return node;
   };
   if node == 0 {
      return node;
   }
   let Some(key) = (unsafe { key_of(reaction) }) else {
      return node;
   };
   let Some(faces) = faces_for(message, &key) else {
      return node;
   };
   let uris = faces
      .iter()
      .map(AsRef::as_ref)
      .take(MOST_FACES)
      .collect::<Vec<&str>>();
   crate::headers::append_faces(node as *mut c_void, &uris, FACE_SIZE) as usize
}

unsafe fn key_of(reaction: usize) -> Option<Key> {
   let count = reaction + COUNT_AT.get()?;
   let field = |before: usize| {
      let raw = Os::read_memory(count - before, size_of::<u64>())?;
      Some(u64::from_le_bytes(raw.try_into().ok()?))
   };
   match field(VARIANT_BEFORE_COUNT)? {
      CUSTOM => {
         field(CUSTOM_BEFORE_COUNT)
            .filter(|&id| id >= SMALLEST_ID)
            .map(Key::Custom)
      },
      UNICODE => {
         unsafe { smol_str(count - NAME_BEFORE_COUNT) }.map(|name| Key::Unicode(plain(&name)))
      },
      _ => None,
   }
}

unsafe fn smol_str(at: usize) -> Option<String> {
   let raw = Os::read_memory(at, 24)?;
   let tag = raw[0];
   let bytes = if tag < SMOL_INLINE {
      raw.get(1..1 + usize::from(tag))?.to_vec()
   } else {
      let word =
         |from: usize| usize::from_le_bytes(raw[from..from + 8].try_into().unwrap_or_default());
      let (ptr, len) = if tag == SMOL_STATIC {
         (word(8), word(16))
      } else {
         (word(8) + 16, word(16))
      };
      if ptr == 0 || len == 0 || len > MAX_NAME {
         return None;
      }
      Os::read_memory(ptr, len)?
   };
   String::from_utf8(bytes)
      .ok()
      .filter(|name| !name.is_empty())
}

fn plain(name: &str) -> String {
   name.chars().filter(|&c| c != '\u{FE0F}').collect()
}

fn key_from(text: &str) -> Option<Key> {
   if let Some((_, id)) = text.rsplit_once(':')
      && let Ok(id) = id.parse::<u64>()
   {
      return Some(Key::Custom(id));
   }
   (!text.is_empty()).then(|| Key::Unicode(plain(text)))
}

fn faces_for(message: u64, key: &Key) -> Option<Vec<Arc<str>>> {
   let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
   match cache.get(&message) {
      Some(Entry::Ready(lines)) => {
         return lines
            .iter()
            .find(|(line, _)| line == key)
            .map(|(_, faces)| faces.clone())
            .filter(|faces| !faces.is_empty());
      },
      Some(Entry::Pending) => return None,
      None => {},
   }
   if cache.len() >= MAX_MESSAGES {
      cache.clear();
   }
   cache.insert(message, Entry::Pending);
   drop(cache);
   if let Some(tx) = worker() {
      let _ = tx.send(message);
   }
   None
}

fn worker() -> Option<&'static mpsc::Sender<u64>> {
   if let Some(tx) = WORKER.get() {
      return Some(tx);
   }
   let (tx, rx) = mpsc::channel::<u64>();
   let spawned = std::thread::Builder::new()
      .name("velacord-reaction-faces".to_owned())
      .spawn(move || render_requests(&rx));
   if let Err(err) = spawned {
      log::warn!("reaction faces: no thread to render on: {err}");
      return None;
   }
   let _ = WORKER.set(tx);
   WORKER.get()
}

fn render_requests(rx: &mpsc::Receiver<u64>) {
   while let Ok(message) = rx.recv() {
      if !active() {
         continue;
      }
      let lines = phoenix_runtime::wasm_decorate(Decoration::ReactionFaces, message)
         .iter()
         .flat_map(|rendered| &rendered.pieces)
         .filter_map(|piece| {
            let key = key_from(&piece.text)?;
            let faces = piece
               .icons
               .iter()
               .filter_map(|glyph| glyph.uri.as_deref().map(Arc::<str>::from))
               .collect::<Vec<_>>();
            Some((key, faces))
         })
         .collect::<Vec<_>>();
      let drawn = lines.iter().any(|(_, faces)| !faces.is_empty());
      let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
      if matches!(cache.get(&message), Some(Entry::Pending)) {
         cache.insert(message, Entry::Ready(lines));
      }
      drop(cache);
      if drawn {
         redraw();
      }
   }
}

pub fn redecorate(message: Option<u64>) {
   {
      let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
      match message {
         Some(message) => {
            if cache.remove(&message).is_none() {
               return;
            }
         },
         None => cache.clear(),
      }
   }
   redraw();
}
