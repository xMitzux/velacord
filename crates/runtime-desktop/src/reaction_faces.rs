use std::{
   cell::Cell,
   collections::HashMap,
   ffi::c_void,
   sync::{
      Arc,
      LazyLock,
      Mutex,
      OnceLock,
   },
};

use phoenix_hook::{
   image::Image,
   x86::where_call_leads,
};
use phoenix_runtime::Decoration;
use phoenix_sigs::locate::reaction_pill::reaction_pill;

use crate::{
   detour::Original,
   located::{
      self,
      LazyMap,
      OrWarn,
   },
   os,
   redraw::{
      self,
      Target,
   },
   soon::Queue,
   switches::{
      ForNow,
      locked,
   },
};

type RenderCall = unsafe extern "C" fn(usize, usize, usize) -> usize;
type ListCall = unsafe extern "C" fn(usize, usize) -> usize;
type BuildMenuCall = unsafe extern "C" fn(usize, usize, usize, usize) -> usize;

const VARIANT_BEFORE_COUNT: usize = 56;
const CUSTOM_BEFORE_COUNT: usize = 48;
const NAME_BEFORE_COUNT: usize = 24;
const CUSTOM: u64 = 0x8000_0000_0000_0000;
const UNICODE: u64 = 0x8000_0000_0000_0001;
const SMALLEST_ID: u64 = 1 << 32;
const FACE_SIZE: f32 = 16.0;
const MOST_FACES: usize = 3;
const MESSAGE_LIMIT: usize = 2_000;
const NAME_CAP: usize = 64;
const SMOL_INLINE: u8 = 24;
const SMOL_STATIC: u8 = 24;
const PILLS: Target = Target::View(usize::MAX - 0x300);

#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
   Custom(u64),
   Unicode(String),
}

enum Entry {
   Pending,
   Ready(Vec<(Key, Vec<Arc<str>>)>),
}

static RENDER: Original<RenderCall> = Original::new();
static LIST: Original<ListCall> = Original::new();
static BUILDERS: [Original<BuildMenuCall>; 2] = [const { Original::new() }; 2];
static COUNT_AT: OnceLock<usize> = OnceLock::new();
static CACHE: LazyLock<Mutex<HashMap<u64, Entry>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static ASKED: Queue = Queue::new("velacord-reaction-faces", |message, _| render(message));

thread_local! {
   static PILL: Cell<Option<(u64, usize)>> = const { Cell::new(None) };
}

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::get("reaction_pill::pill", || reaction_pill(ix));
   let Some(found) = found.or_warn("reaction faces", "") else {
      return;
   };
   let call = image
      .read(found.inner, 6)
      .or_else(|| image.read(found.inner, 5));
   if call
      .and_then(|code| where_call_leads(image, code, found.inner))
      .is_none()
   {
      return log::warn!("reaction faces: no call at {:#x}", found.inner);
   }
   if found.count < VARIANT_BEFORE_COUNT {
      return log::warn!(
         "reaction faces: no emoji before the count at +{:#x}",
         found.count
      );
   }
   COUNT_AT.get_or_init(|| found.count);
   let what = "reaction faces: pill hook failed";
   if !unsafe { RENDER.at_entry(image, found.render, render_pill, what) } {
      return;
   }
   let own = [build::<0> as BuildMenuCall, build::<1>];
   for ((original, own), builder) in BUILDERS.iter().zip(own).zip(found.builders) {
      unsafe { original.at_entry(image, builder, own, "reaction faces: builder hook failed") };
   }
   let what = "reaction faces: inner hook failed";
   if unsafe { LIST.at_call(image, found.inner, list_faces, what) } {
      log::info!(
         "reaction faces: hooked @ {:#x}, inner @ {:#x}",
         found.render,
         found.inner
      );
   }
}

fn active() -> bool {
   phoenix_runtime::wasm_decorates(Decoration::ReactionFaces)
}

unsafe extern "C" fn build<const AT: usize>(
   out: usize,
   data: usize,
   window: usize,
   cx: usize,
) -> usize {
   if window != 0 && active() {
      unsafe { redraw::capture(PILLS, window as *mut c_void) };
   }
   unsafe { BUILDERS[AT].function()(out, data, window, cx) }
}

fn redraw_pills() {
   redraw::redraw_somehow(&[PILLS, Target::Messages]);
}

unsafe extern "C" fn render_pill(message: usize, reaction: usize, props: usize) -> usize {
   let id = message as u64;
   let pill = (active() && id >= SMALLEST_ID && reaction != 0).then_some((id, reaction));
   let _pill = ForNow::set(&PILL, pill);
   unsafe { RENDER.function()(message, reaction, props) }
}

unsafe extern "C" fn list_faces(node: usize, list: usize) -> usize {
   let node = unsafe { LIST.function()(node, list) };
   let pill = PILL.take().filter(|_| node != 0);
   let faces = pill.and_then(|(message, reaction)| {
      let key = unsafe { key_of(reaction) }?;
      faces_for(message, &key)
   });
   let Some(faces) = faces else {
      return node;
   };
   let uris: Vec<&str> = faces.iter().take(MOST_FACES).map(AsRef::as_ref).collect();
   crate::headers::append_faces(node as *mut c_void, &uris, FACE_SIZE) as usize
}

unsafe fn key_of(reaction: usize) -> Option<Key> {
   let count = reaction + COUNT_AT.get()?;
   let field = |before: usize| {
      let raw = os::copy_from_process(count - before, size_of::<u64>())?;
      Some(u64::from_le_bytes(raw.try_into().ok()?))
   };
   match field(VARIANT_BEFORE_COUNT)? {
      CUSTOM => {
         field(CUSTOM_BEFORE_COUNT)
            .filter(|&id| id >= SMALLEST_ID)
            .map(Key::Custom)
      },
      UNICODE => {
         unsafe { text_kept_short(count - NAME_BEFORE_COUNT) }
            .map(|name| Key::Unicode(plain(&name)))
      },
      _ => None,
   }
}

unsafe fn text_kept_short(at: usize) -> Option<String> {
   let raw = os::copy_from_process(at, 24)?;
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
      if ptr == 0 || len == 0 || len > NAME_CAP {
         return None;
      }
      os::copy_from_process(ptr, len)?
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
   let mut cache = locked(&CACHE);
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
   if cache.len() >= MESSAGE_LIMIT {
      cache.clear();
   }
   cache.insert(message, Entry::Pending);
   drop(cache);
   ASKED.send(message);
   None
}

fn render(message: u64) {
   if !active() {
      return;
   }
   let rendered = phoenix_runtime::wasm_decorate(Decoration::ReactionFaces, message);
   let pieces = rendered.iter().flat_map(|rendered| &rendered.pieces);
   let lines = pieces.filter_map(|piece| {
      let pictures = piece.icons.iter().filter_map(|glyph| glyph.uri.as_deref());
      Some((key_from(&piece.text)?, pictures.map(Arc::from).collect()))
   });
   let lines = lines.collect::<Vec<(Key, Vec<Arc<str>>)>>();
   let is_drawn = lines.iter().any(|(_, faces)| !faces.is_empty());
   if let Some(entry @ Entry::Pending) = locked(&CACHE).get_mut(&message) {
      *entry = Entry::Ready(lines);
   }
   if is_drawn {
      redraw_pills();
   }
}

pub fn redecorate(message: Option<u64>) {
   {
      let mut cache = locked(&CACHE);
      match message {
         Some(message) => {
            if cache.remove(&message).is_none() {
               return;
            }
         },
         None => cache.clear(),
      }
   }
   redraw_pills();
}
