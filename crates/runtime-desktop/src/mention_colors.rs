use std::{
   cell::{
      Cell,
      RefCell,
   },
   collections::{
      BTreeSet,
      HashMap,
   },
   sync::{
      Condvar,
      LazyLock,
      Mutex,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         Ordering,
      },
      mpsc,
   },
   time::{
      Duration,
      Instant,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::Decoration;
use phoenix_sigs::locate::mention_color::{
   ComposerMention,
   ITEM_BYTES,
   ITEM_TAIL,
   LINK_BYTES,
   LINK_ID,
   LINK_TAG,
   LINKS_LEN,
   LINKS_PTR,
   MOST_AVATAR_COPIES,
   MOST_ITEM_BYTES,
   MOST_ROLE_COLORS,
   MemberGroup,
   MentionAvatar,
   MentionColor,
   PictureScale,
   ROLE_COLORS_LEN,
   RoleGradient,
   TextCopy,
   TextRun,
   USER_LINK,
   composer_mention,
   member_group,
   mention_avatar,
   mention_color,
};

use crate::{
   cache::{
      Drawn,
      batch,
   },
   soon::Queue,
};

type ColorFn = unsafe extern "C" fn(*mut u8, *const u8, *const u8, *const u8, *const u8) -> *mut u8;
type SpanAtFn = unsafe extern "C" fn(*mut u8, *const u8, usize) -> *mut u8;
type RunStyleFn = unsafe extern "C" fn(*mut u8, *const u8, usize, usize, usize) -> usize;
type PairFn = unsafe extern "C" fn(*mut u8, *const u8) -> *mut u8;
type UserMentionFn = unsafe extern "C" fn(
   *mut u8,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
) -> *mut u8;
type RgbFn = unsafe extern "C" fn(*mut u8, *const u8, u32, u32) -> *mut u8;

const MAX_ENTRIES: usize = 2048;
const MAX_LINKS: usize = 4096;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Look {
   tint:   Option<u32>,
   stops:  Vec<u32>,
   avatar: Option<std::sync::Arc<str>>,
}

enum Entry {
   Pending { round: u64, shown: Option<Look> },
   Old(Look),
   Ready(Look),
}

#[derive(Default)]
struct Looks {
   entries: HashMap<u64, Entry>,
   round:   u64,
   drawn:   Drawn,
}

impl Looks {
   fn ask(&mut self, user: u64) -> (Option<Look>, bool) {
      match self.entries.get(&user) {
         Some(Entry::Ready(look)) => return (Some(look.clone()), false),
         Some(Entry::Pending { shown, .. }) => return (shown.clone(), false),
         Some(Entry::Old(_)) | None => {},
      }
      if self.entries.len() >= MAX_ENTRIES {
         self.entries.clear();
      }
      let shown = match self.entries.remove(&user) {
         Some(Entry::Old(look)) => Some(look),
         _ => None,
      };
      self.round += 1;
      let round = self.round;
      self.entries.insert(user, Entry::Pending {
         round,
         shown: shown.clone(),
      });
      (shown, true)
   }

   fn round_of(&self, user: u64) -> Option<u64> {
      match self.entries.get(&user) {
         Some(Entry::Pending { round, .. }) => Some(*round),
         _ => None,
      }
   }

   fn answer(&mut self, user: u64, asked: u64, look: Look) -> bool {
      let Some(Entry::Pending { round, shown }) = self.entries.get(&user) else {
         return false;
      };
      if *round != asked {
         return false;
      }
      let changed = shown
         .as_ref()
         .map_or(look != Look::default(), |shown| *shown != look);
      self.entries.insert(user, Entry::Ready(look));
      changed
   }

   fn outdate(&mut self, user: u64) {
      let shown = match self.entries.remove(&user) {
         Some(Entry::Ready(look) | Entry::Old(look)) => Some(look),
         Some(Entry::Pending { shown, .. }) => shown,
         None => None,
      };
      if let Some(look) = shown {
         self.entries.insert(user, Entry::Old(look));
      }
   }

   fn ask_again(&mut self, user: u64) -> bool {
      if !self.entries.contains_key(&user) {
         return false;
      }
      self.outdate(user);
      self.ask(user).1
   }

   fn ask_shown_again(&mut self, now: Instant) -> Vec<u64> {
      let shown = self.drawn.lately(now);
      let known = self.entries.keys().copied().collect::<Vec<_>>();
      let (asked, waiting): (Vec<_>, Vec<_>) =
         known.into_iter().partition(|user| shown.contains(user));
      for user in waiting {
         self.outdate(user);
      }
      asked
         .into_iter()
         .filter(|&user| self.ask_again(user))
         .collect()
   }
}

static ORIGINAL: OnceLock<ColorFn> = OnceLock::new();
static SPAN_AT: OnceLock<SpanAtFn> = OnceLock::new();
static RUN_STYLE: OnceLock<(RunStyleFn, TextRun)> = OnceLock::new();
static RGB: OnceLock<RgbFn> = OnceLock::new();
static LAYOUT: OnceLock<MentionColor> = OnceLock::new();
static PAIR: OnceLock<PairFn> = OnceLock::new();
static USER_MENTION: OnceLock<UserMentionFn> = OnceLock::new();
static CACHE: LazyLock<Mutex<Looks>> = LazyLock::new(Mutex::default);
static ASKED: Queue = Queue::new("velacord-mention-colors", render_requests);
static SETTLED: Condvar = Condvar::new();
static REDRAW: AtomicBool = AtomicBool::new(false);
const ROLE_FILL: f32 = 0.15;
const HEADER_WAIT: Duration = Duration::from_millis(25);
const HEADER_REST: Duration = Duration::from_millis(250);
const RETRY_BUSY: Duration = Duration::from_millis(100);
const MOST_RETRIES: u8 = 100;

thread_local! {
   static LAST: Cell<(usize, usize, usize)> = const { Cell::new((0, 0, 0)) };
   static COLORED: Cell<Option<[u8; 16]>> = const { Cell::new(None) };
   static COMPOSER_USER: Cell<u64> = const { Cell::new(0) };
   static HEADER_UNTIL: Cell<Option<Instant>> = const { Cell::new(None) };
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   let found = match crate::located::get("mention_color::text_color", || mention_color(ix)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("mention colors: {err}");
         return;
      },
   };
   let _ = RGB.set(unsafe { std::mem::transmute::<usize, RgbFn>(found.rgb) });
   let _ = LAYOUT.set(found);
   match (found.span_at, found.run) {
      (Some(span_at), _) => install_text(image, found.func, span_at),
      (None, Some(run)) => install_runs(image, found.func, run, found.gradient),
      (None, None) => {
         log::warn!(
            "mention colors: the span lookup is inlined, mentions keep their own text color"
         )
      },
   }
   install_groups(image, ix);
   install_composer(image, ix);
   install_avatars(image, ix);
}

fn install_text(image: &Image<'static>, func: usize, span_at: usize) {
   let Some(original) = (unsafe {
      crate::hook::<SpanAtFn>(
         image,
         span_at,
         span_at_detour as *const () as usize,
         "mention colors: span hook failed",
      )
   }) else {
      return;
   };
   let _ = SPAN_AT.set(original);
   if install_color(image, func) {
      log::info!("mention colors: hooked @ {func:#x}, spans @ {span_at:#x}");
   }
}

fn install_runs(image: &Image<'static>, func: usize, run: TextRun, gradient: Option<RoleGradient>) {
   let Some(original) = (unsafe {
      crate::hook::<RunStyleFn>(
         image,
         run.style,
         run_style_detour as *const () as usize,
         "mention colors: text run hook failed",
      )
   }) else {
      return;
   };
   let _ = RUN_STYLE.set((original, run));
   if install_color(image, func) {
      log::info!(
         "mention colors: hooked @ {func:#x}, text runs @ {:#x}, fill {:x?}",
         run.style,
         run.fill
      );
      install_gradient(image, gradient);
   }
}

type GradientFn = unsafe extern "C" fn(*mut u8, *const u8, *const u8) -> *mut u8;

const NO_GRADIENT: usize = usize::MAX;
const FAKE_SPAN_BYTES: usize = 0x100;

static GRADIENT: OnceLock<(GradientFn, RoleGradient)> = OnceLock::new();

fn install_gradient(image: &Image<'static>, found: Option<RoleGradient>) {
   let Some(found) = found else {
      log::warn!("mention colors: role gradients not found, user mentions keep one color");
      return;
   };
   let fits = LAYOUT
      .get()
      .and_then(|layout| usize::try_from(layout.kind).ok())
      .zip(usize::try_from(found.colors).ok())
      .is_some_and(|(kind, colors)| kind + 4 <= FAKE_SPAN_BYTES && colors + 16 <= FAKE_SPAN_BYTES);
   if !fits {
      log::warn!(
         "mention colors: role gradients have an unknown layout, user mentions keep one color"
      );
      return;
   }
   let Some(original) = (unsafe {
      crate::hook::<GradientFn>(
         image,
         found.func,
         gradient_detour as *const () as usize,
         "mention colors: gradient hook failed",
      )
   }) else {
      return;
   };
   let _ = GRADIENT.set((original, found));
   log::info!("mention colors: role gradients @ {:#x}", found.func);
}

fn gradient_colors(span: *const u8) -> Option<Vec<u32>> {
   let (_, run) = RUN_STYLE.get()?;
   let held = |offset: isize| unsafe { span.offset(offset).cast::<usize>().read_unaligned() };
   let model = held(run.model);
   if model == 0 {
      return None;
   }
   let user = unsafe { mentioned_user(model, held(run.start)) }?;
   let look = look_of(user)?;
   let tint = look.tint?;
   (!look.stops.is_empty()).then(|| {
      std::iter::once(tint)
         .chain(look.stops)
         .take(MOST_ROLE_COLORS)
         .map(|color| color & 0x00FF_FFFF)
         .collect()
   })
}

unsafe extern "C" fn gradient_detour(out: *mut u8, cx: *const u8, span: *const u8) -> *mut u8 {
   let (original, found) = GRADIENT.get().copied().expect("mention gradient original");
   let result = unsafe { original(out, cx, span) };
   if out.is_null()
      || span.is_null()
      || !active()
      || unsafe { read::<usize>(out as usize, 0) } != NO_GRADIENT
   {
      return result;
   }
   let (Some(colors), Some(layout)) = (gradient_colors(span), LAYOUT.get()) else {
      return result;
   };
   let kind = layout.kind.unsigned_abs();
   let at = found.colors.unsigned_abs();
   let mut fake = [0u8; FAKE_SPAN_BYTES];
   fake[kind..kind + 4].copy_from_slice(&found.role.to_le_bytes());
   for (index, color) in colors.iter().enumerate() {
      fake[at + index * 4..at + index * 4 + 4].copy_from_slice(&color.to_le_bytes());
   }
   fake[at + ROLE_COLORS_LEN] = colors.len() as u8;
   unsafe { original(out, cx, fake.as_ptr()) }
}

fn install_color(image: &Image<'static>, func: usize) -> bool {
   let Some(original) = (unsafe {
      crate::hook::<ColorFn>(
         image,
         func,
         detour as *const () as usize,
         "mention colors: hook failed",
      )
   }) else {
      return false;
   };
   ORIGINAL.set(original).is_ok()
}

type GroupFn = unsafe extern "C" fn(
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
   usize,
) -> usize;
type ThemeFn = unsafe extern "C" fn(usize) -> usize;

static GROUP: OnceLock<GroupFn> = OnceLock::new();
static GROUP_LAYOUT: OnceLock<MemberGroup> = OnceLock::new();
static GROUP_ROLES: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());
const MOST_GROUP_ROLES: usize = 512;

fn remember_group(role: u64) {
   let mut roles = GROUP_ROLES.lock().unwrap_or_else(PoisonError::into_inner);
   if roles.len() >= MOST_GROUP_ROLES {
      roles.clear();
   }
   roles.insert(role);
}

fn redraw_groups(changed: impl IntoIterator<Item = u64>) {
   let roles = GROUP_ROLES.lock().unwrap_or_else(PoisonError::into_inner);
   if changed.into_iter().any(|id| roles.contains(&id)) {
      #[cfg(x86_desktop)]
      crate::members::rows_cache::mark_groups();
   }
}

fn install_groups(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   let colors = match crate::located::get("mention_color::composer", || composer_mention(ix)) {
      Ok(found) => found.colors,
      Err(err) => {
         log::warn!("mention colors: member groups: {err}");
         return;
      },
   };
   let found =
      match crate::located::get("mention_color::member_header", || member_group(ix, colors)) {
         Ok(found) => found,
         Err(err) => {
            log::warn!("mention colors: member groups: {err}");
            return;
         },
      };
   let Some(original) = (unsafe {
      crate::hook::<GroupFn>(
         image,
         found.header,
         group_detour as *const () as usize,
         "mention colors: group hook failed",
      )
   }) else {
      return;
   };
   let _ = GROUP.set(original);
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::redraw::watch(crate::redraw::Target::MemberGroups);
   let _ = GROUP_LAYOUT.set(found);
   log::info!("mention colors: member groups hooked @ {:#x}", found.header);
}

unsafe fn header_slot(cx: usize) -> Option<*mut u32> {
   let layout = GROUP_LAYOUT.get()?;
   let theme = unsafe { std::mem::transmute::<usize, ThemeFn>(layout.theme)(cx) };
   if theme == 0 {
      return None;
   }
   let tag: usize = unsafe { read(theme, 0x10) };
   let base: usize = unsafe { read(theme, 0x18) };
   if base == 0 {
      return None;
   }
   let colors = match tag {
      0 => base,
      1 => base + 0x70,
      _ => base + 0x10,
   };
   Some((colors as isize + layout.slot) as *mut u32)
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn group_detour(
   title: usize,
   len: usize,
   a3: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
   a8: usize,
   a9: usize,
   a10: usize,
   a11: usize,
   cx: usize,
) -> usize {
   let original = GROUP.get().copied().expect("member group original");
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::redraw::capture_listed(crate::redraw::Target::MemberGroups);
   let role = (title != 0 && (1..=20).contains(&len))
      .then(|| unsafe { std::slice::from_raw_parts(title as *const u8, len) })
      .and_then(|bytes| std::str::from_utf8(bytes).ok())
      .and_then(|text| text.parse::<u64>().ok());
   if let Some(role) = role {
      remember_group(role);
   }
   let color = role.filter(|_| active()).and_then(color_now);
   let slot = color.and_then(|_| unsafe { header_slot(cx) });
   let (Some(color), Some(slot)) = (color, slot) else {
      return unsafe { original(title, len, a3, a4, a5, a6, a7, a8, a9, a10, a11, cx) };
   };
   unsafe {
      let saved = slot.read_unaligned();
      slot.write_unaligned(((color & 0x00FF_FFFF) << 8) | 0xFF);
      let result = original(title, len, a3, a4, a5, a6, a7, a8, a9, a10, a11, cx);
      slot.write_unaligned(saved);
      result
   }
}

fn install_composer(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   let found: ComposerMention =
      match crate::located::get("mention_color::composer", || composer_mention(ix)) {
         Ok(found) => found,
         Err(err) => {
            log::warn!("mention colors: composer: {err}");
            return;
         },
      };
   let Some(user) = found.user else {
      log::info!("mention colors: a mention keeps its normal color while it is typed");
      return;
   };
   let Some(pair) = (unsafe {
      crate::hook::<PairFn>(
         image,
         found.colors,
         pair_detour as *const () as usize,
         "mention colors: composer colors hook failed",
      )
   }) else {
      return;
   };
   let _ = PAIR.set(pair);
   let Some(original) = (unsafe {
      crate::hook::<UserMentionFn>(
         image,
         user,
         user_mention_detour as *const () as usize,
         "mention colors: composer mention hook failed",
      )
   }) else {
      return;
   };
   let _ = USER_MENTION.set(original);
   log::info!(
      "mention colors: composer hooked @ {user:#x}, colors @ {:#x}",
      found.colors
   );
}

fn redraw() {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   {
      use crate::redraw::Target;
      crate::redraw::invalidate_or_fallback(&[
         Target::Messages,
         Target::Channels,
         Target::Voice,
         Target::Members,
         Target::MemberGroups,
      ]);
   }
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   crate::accessories::redraw();
}

fn active() -> bool {
   phoenix_runtime::wasm_decorates(Decoration::MentionName)
}

pub fn redecorate(user: Option<u64>) {
   if let Some(user) = user
      && active()
      && ASKED.is_running()
   {
      let asked = CACHE
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .ask_again(user);
      if asked {
         ASKED.send(user);
      }
      return;
   }
   if user.is_none() && active() && ASKED.is_running() {
      let asked = CACHE
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .ask_shown_again(Instant::now());
      if !asked.is_empty() {
         #[cfg(x86_desktop)]
         crate::members::rows_cache::mark_groups();
         REDRAW.store(true, Ordering::Release);
         for user in asked {
            ASKED.send(user);
         }
         return;
      }
   }
   {
      let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
      match user {
         Some(user) => cache.outdate(user),
         None => cache.entries.clear(),
      }
   }
   match user {
      Some(user) => redraw_groups([user]),
      #[cfg(x86_desktop)]
      None => crate::members::rows_cache::mark_groups(),
      #[cfg(not(x86_desktop))]
      None => {},
   }
   redraw();
}

fn render_requests(first: u64, waiting: &mpsc::Receiver<u64>) {
   let mut changed = Vec::new();
   let mut busy = Vec::new();
   for user in batch(first, waiting) {
      if !active() {
         break;
      }
      match render(user) {
         Outcome::Same => {},
         Outcome::Changed => changed.push(user),
         Outcome::Busy => busy.push(user),
      }
   }
   SETTLED.notify_all();
   let wanted = REDRAW.swap(false, Ordering::AcqRel);
   if wanted || !changed.is_empty() {
      redraw_groups(changed);
      redraw();
   }
   if !busy.is_empty() {
      ask_again(busy);
   }
}

enum Outcome {
   Same,
   Changed,
   Busy,
}

fn render(user: u64) -> Outcome {
   thread_local! {
      static TRIES: RefCell<HashMap<u64, u8>> = RefCell::new(HashMap::new());
   }

   let looks = || CACHE.lock().unwrap_or_else(PoisonError::into_inner);
   let Some(round) = looks().round_of(user) else {
      return Outcome::Same;
   };
   let (rendered, is_busy) = phoenix_runtime::wasm_decorate_tried(Decoration::MentionName, user);
   let is_early = TRIES.with_borrow_mut(|tries| {
      let tried = tries.remove(&user).unwrap_or(0);
      let is_early = is_busy && tried < MOST_RETRIES;
      if is_early {
         tries.insert(user, tried + 1);
      }
      is_early
   });
   if is_early {
      return Outcome::Busy;
   }
   if looks().answer(user, round, look_from(&rendered)) {
      Outcome::Changed
   } else {
      Outcome::Same
   }
}

fn ask_again(users: Vec<u64>) {
   let spawned = std::thread::Builder::new()
      .name("velacord-mention-colors-retry".to_owned())
      .spawn(move || {
         std::thread::sleep(RETRY_BUSY);
         for user in users {
            if !ASKED.send(user) {
               return;
            }
         }
      });
   if let Err(err) = spawned {
      log::warn!("mention colors: no thread to ask again: {err}");
   }
}

fn look_from(rendered: &[phoenix_runtime::Rendered]) -> Look {
   let tinted = rendered.iter().find(|rendered| rendered.tint.is_some());
   let stops = tinted
      .map(|rendered| {
         rendered
            .pieces
            .iter()
            .filter(|piece| piece.text.is_empty() && piece.icons.is_empty())
            .filter_map(|piece| piece.color)
            .collect()
      })
      .unwrap_or_default();
   let avatar = rendered
      .iter()
      .flat_map(|rendered| &rendered.pieces)
      .flat_map(|piece| &piece.icons)
      .find_map(|glyph| glyph.uri.as_deref().map(std::sync::Arc::<str>::from));
   Look {
      tint: tinted.and_then(|rendered| rendered.tint),
      stops,
      avatar,
   }
}

pub fn voice_style(user: u64) -> Option<(u32, Vec<u32>)> {
   if !active() {
      return None;
   }
   let look = look_of(user)?;
   Some((look.tint?, look.stops))
}

fn color_of(user: u64) -> Option<u32> {
   look_of(user).and_then(|look| look.tint)
}

fn avatar_of(user: u64) -> Option<std::sync::Arc<str>> {
   look_of(user).and_then(|look| look.avatar)
}

fn look_of(user: u64) -> Option<Look> {
   let (shown, ask) = {
      let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
      cache.drawn.note(user, Instant::now());
      cache.ask(user)
   };
   if ask {
      ASKED.send(user);
   }
   shown
}

fn header_deadline(last: Option<Instant>, now: Instant) -> Instant {
   last
      .filter(|&last| now < last + HEADER_REST)
      .unwrap_or(now + HEADER_WAIT)
}

fn color_now(id: u64) -> Option<u32> {
   if let Some(color) = color_of(id) {
      return Some(color);
   }
   let deadline = header_deadline(HEADER_UNTIL.get(), Instant::now());
   HEADER_UNTIL.set(Some(deadline));
   let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
   loop {
      match cache.entries.get(&id) {
         Some(Entry::Pending {
            shown: Some(look), ..
         }) => return look.tint,
         Some(Entry::Pending { .. }) => {},
         Some(Entry::Ready(look)) => return look.tint,
         Some(Entry::Old(_)) | None => return None,
      }
      let left = deadline.saturating_duration_since(Instant::now());
      if left.is_zero() {
         return None;
      }
      cache = SETTLED
         .wait_timeout(cache, left)
         .unwrap_or_else(PoisonError::into_inner)
         .0;
   }
}

unsafe fn read<T: Copy>(base: usize, offset: usize) -> T {
   unsafe { ((base + offset) as *const T).read_unaligned() }
}

unsafe fn link_at(model: usize, pos: usize, wanted: u32) -> Option<usize> {
   let list: usize = unsafe { read(model, LINKS_PTR) };
   let len: usize = unsafe { read(model, LINKS_LEN) };
   if list == 0 || len > MAX_LINKS {
      return None;
   }
   (0..len)
      .map(|index| list + index * LINK_BYTES)
      .find(|&link| {
         let start: usize = unsafe { read(link, 0) };
         let end: usize = unsafe { read(link, 8) };
         let tag: u32 = unsafe { read(link, LINK_TAG) };
         start <= pos && pos < end && tag == wanted
      })
}

unsafe fn mentioned_user(model: usize, pos: usize) -> Option<u64> {
   unsafe { link_at(model, pos, USER_LINK) }.map(|link| unsafe { read::<u64>(link, LINK_ID) })
}

unsafe fn mentioned_role(model: usize, pos: usize) -> Option<u64> {
   let link = unsafe { link_at(model, pos, ROLE_LINK) }?;
   Some(unsafe { read::<u64>(link, ROLE_ID) }).filter(|id| *id > 1 << 32)
}

unsafe extern "C" fn detour(
   out: *mut u8,
   theme: *const u8,
   context: *const u8,
   fallback: *const u8,
   span: *const u8,
) -> *mut u8 {
   let original = ORIGINAL.get().copied().expect("mention colors original");
   let result = unsafe { original(out, theme, context, fallback, span) };
   let (last, model, pos) = LAST.with(Cell::get);
   if out.is_null() || span.is_null() || last != span as usize || model == 0 || !active() {
      return result;
   }
   let Some(layout) = LAYOUT.get() else {
      return result;
   };
   let kind: u32 = unsafe { read(span as usize, layout.kind.unsigned_abs()) };
   if kind == u32::MAX {
      return result;
   }
   let Some(user) = (unsafe { mentioned_user(model, pos) }) else {
      return result;
   };
   let Some(color) = color_of(user) else {
      return result;
   };
   let Some(rgb) = RGB.get().copied() else {
      return result;
   };
   let mut converted = [0u32; 8];
   unsafe {
      rgb(
         converted.as_mut_ptr().cast(),
         context,
         1,
         color & 0x00FF_FFFF,
      );
      if converted[0] != 0 {
         std::ptr::copy_nonoverlapping(converted.as_ptr().add(1).cast::<u8>(), out, 16);
         COLORED.set(Some(out.cast::<[u8; 16]>().read_unaligned()));
      }
   }
   result
}

fn convert(color: u32, context: *const u8) -> Option<[u8; 16]> {
   let rgb = RGB.get().copied()?;
   let mut converted = [0u32; 8];
   unsafe {
      rgb(
         converted.as_mut_ptr().cast(),
         context,
         1,
         color & 0x00FF_FFFF,
      )
   };
   (converted[0] != 0).then(|| {
      let mut hsla = [0u8; 16];
      unsafe {
         std::ptr::copy_nonoverlapping(
            converted.as_ptr().add(1).cast::<u8>(),
            hsla.as_mut_ptr(),
            16,
         )
      };
      hsla
   })
}

fn faded(mut hsla: [u8; 16], strength: f32) -> [u8; 16] {
   hsla[12..16].copy_from_slice(&strength.to_le_bytes());
   hsla
}

unsafe fn fill_behind(out: *mut u8, fill: isize, color: [u8; 16]) {
   let drawn = unsafe { out.offset(fill) };
   if unsafe { drawn.cast::<u32>().read_unaligned() } == 1 {
      unsafe {
         drawn
            .add(4)
            .cast::<[u8; 16]>()
            .write_unaligned(faded(color, ROLE_FILL))
      };
   }
}

#[repr(C)]
struct PlainContext {
   strength: f32,
   pad:      u32,
   disabled: u8,
}

unsafe extern "C" fn user_mention_detour(
   out: *mut u8,
   a2: usize,
   a3: usize,
   a4: usize,
   a5: usize,
   a6: usize,
   a7: usize,
   a8: usize,
   a9: usize,
   a10: usize,
   a11: usize,
) -> *mut u8 {
   let original = USER_MENTION
      .get()
      .copied()
      .expect("composer mention original");
   let previous = COMPOSER_USER.with(|user| user.replace(a2 as u64));
   let result = unsafe { original(out, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11) };
   COMPOSER_USER.with(|user| user.set(previous));
   result
}

unsafe extern "C" fn pair_detour(out: *mut u8, cx: *const u8) -> *mut u8 {
   let original = PAIR.get().copied().expect("composer colors original");
   let result = unsafe { original(out, cx) };
   let user = COMPOSER_USER.with(Cell::get);
   if user == 0 || out.is_null() || !active() {
      return result;
   }
   let context = PlainContext {
      strength: 1.0,
      pad:      0,
      disabled: 0,
   };
   if let Some(color) = color_of(user)
      && let Some(hsla) = convert(color, (&raw const context).cast())
   {
      unsafe {
         std::ptr::copy_nonoverlapping(hsla.as_ptr(), out, 16);
         std::ptr::copy_nonoverlapping(faded(hsla, 0.2).as_ptr(), out.add(16), 16);
      }
   }
   result
}

unsafe extern "C" fn span_at_detour(out: *mut u8, model: *const u8, pos: usize) -> *mut u8 {
   let original = SPAN_AT
      .get()
      .copied()
      .expect("mention colors span original");
   LAST.with(|last| last.set((out as usize, model as usize, pos)));
   unsafe { original(out, model, pos) }
}

unsafe extern "C" fn run_style_detour(
   out: *mut u8,
   span: *const u8,
   flat: usize,
   theme: usize,
   fallback: usize,
) -> usize {
   let (original, run) = RUN_STYLE.wait();
   if !span.is_null() {
      let held = |offset: isize| unsafe { span.offset(offset).cast::<usize>().read_unaligned() };
      LAST.set((span as usize, held(run.model), held(run.start)));
   }
   COLORED.set(None);
   let result = unsafe { original(out, span, flat, theme, fallback) };
   LAST.set((0, 0, 0));
   if let (Some(fill), Some(color)) = (run.fill, COLORED.take())
      && !out.is_null()
   {
      unsafe { fill_behind(out, fill, color) };
   }
   result
}

type ExtrasFn =
   unsafe extern "C" fn(*mut u8, *mut u8, usize, usize, usize, usize, usize) -> *mut u8;
type InlineFn = unsafe extern "C" fn(*mut u8, *mut u8, *const u8) -> *mut u8;
type SourceFn = unsafe extern "C" fn(*mut u8, *mut [usize; 3], u8, f32) -> *mut u8;
type ScaleFn = unsafe extern "C" fn(f32) -> f32;
type FixedFn = unsafe extern "C" fn() -> bool;
type ReadScaleFn = unsafe extern "C" fn(usize) -> f32;
type CopyFn = unsafe extern "C" fn(*mut u8, *const u8, usize) -> *mut u8;
type ConvertFn = unsafe extern "C" fn(*mut u8, *mut [usize; 3]) -> *mut u8;

const BUILDER_BYTES: usize = 168;
const ROLE_LINK: u32 = 7;
const ROLE_ID: usize = 32;
const AVATAR_ID: &str = "mention-avatar";

static EXTRAS: [OnceLock<ExtrasFn>; MOST_AVATAR_COPIES] =
   [const { OnceLock::new() }; MOST_AVATAR_COPIES];
static AVATAR_LAYOUTS: OnceLock<Vec<MentionAvatar>> = OnceLock::new();
const EXTRAS_DETOURS: [ExtrasFn; MOST_AVATAR_COPIES] = [
   extras_detour::<0>,
   extras_detour::<1>,
   extras_detour::<2>,
   extras_detour::<3>,
   extras_detour::<4>,
   extras_detour::<5>,
   extras_detour::<6>,
   extras_detour::<7>,
   extras_detour::<8>,
   extras_detour::<9>,
   extras_detour::<10>,
   extras_detour::<11>,
   extras_detour::<12>,
   extras_detour::<13>,
   extras_detour::<14>,
   extras_detour::<15>,
];

const fn fits(layout: &MentionAvatar) -> bool {
   layout.item <= MOST_ITEM_BYTES
      && layout.tail >= ITEM_TAIL
      && layout.item >= layout.tail
      && layout.item - layout.tail == ITEM_BYTES - ITEM_TAIL
}

fn install_avatars(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   let found = match crate::located::get("mention_color::avatar_extras_all", || mention_avatar(ix))
   {
      Ok(found) => found,
      Err(err) => {
         log::warn!("mention colors: avatars: {err}");
         return;
      },
   };
   if found.is_empty() || found.len() > MOST_AVATAR_COPIES || !found.iter().all(fits) {
      log::warn!(
         "mention colors: avatars: {} mention extras with an unknown layout",
         found.len()
      );
      return;
   }
   let _ = AVATAR_LAYOUTS.set(found.clone());
   let mut hooked = 0;
   for (copy, layout) in found.iter().enumerate() {
      let Some(original) = (unsafe {
         crate::hook::<ExtrasFn>(
            image,
            layout.extras,
            EXTRAS_DETOURS[copy] as *const () as usize,
            "mention colors: avatar hook failed",
         )
      }) else {
         continue;
      };
      if EXTRAS[copy].set(original).is_ok() {
         hooked += 1;
      }
   }
   log::info!(
      "mention colors: avatars hooked in {hooked} of {} copies, {}-byte items",
      found.len(),
      found[0].item
   );
}

fn owned_string(text: &str) -> Option<[usize; 3]> {
   let ptr = crate::gpui::host_alloc(text.len().max(1), 1)?;
   if ptr.is_null() {
      return None;
   }
   unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), ptr, text.len()) };
   Some([text.len(), ptr as usize, text.len()])
}

unsafe fn scaled(scale: PictureScale, font: f32) -> f32 {
   match scale {
      PictureScale::Whole(func) => unsafe { std::mem::transmute::<usize, ScaleFn>(func)(font) },
      PictureScale::Parts {
         fixed,
         read,
         screen,
         zoom,
      } => {
         let read = unsafe { std::mem::transmute::<usize, ReadScaleFn>(read) };
         let size = font * unsafe { read(screen) };
         if unsafe { std::mem::transmute::<usize, FixedFn>(fixed)() } {
            size
         } else {
            size * unsafe { read(zoom) }
         }
      },
   }
}

unsafe fn copy_text(copy: TextCopy, out: *mut u8, text: &str) -> Option<()> {
   match copy {
      TextCopy::Owned(func) => {
         let mut owned = owned_string(text)?;
         unsafe { std::mem::transmute::<usize, ConvertFn>(func)(out, &raw mut owned) };
      },
      TextCopy::Borrowed(func) => {
         unsafe { std::mem::transmute::<usize, CopyFn>(func)(out, text.as_ptr(), text.len()) };
      },
   }
   Some(())
}

unsafe fn avatar_item(
   layout: &MentionAvatar,
   url: &str,
   font: f32,
   at: usize,
   round: bool,
) -> Option<[u8; MOST_ITEM_BYTES]> {
   let mut item = [0u8; MOST_ITEM_BYTES];
   let shift = layout.tail - ITEM_TAIL;
   let mut source_url = owned_string(url)?;
   unsafe {
      let source = std::mem::transmute::<usize, SourceFn>(layout.source);
      source(
         item.as_mut_ptr(),
         &raw mut source_url,
         6,
         scaled(layout.scale, font),
      );
      copy_text(layout.convert, item.as_mut_ptr().add(32), url)?;
      let put = |at: usize, bytes: &[u8], item: &mut [u8; MOST_ITEM_BYTES]| {
         item[shift + at..shift + at + bytes.len()].copy_from_slice(bytes);
      };
      put(56, &[0xFF], &mut item);
      put(80, &[24], &mut item);
      put(88, &(AVATAR_ID.as_ptr() as usize).to_le_bytes(), &mut item);
      put(96, &AVATAR_ID.len().to_le_bytes(), &mut item);
      put(104, &at.to_le_bytes(), &mut item);
      put(132, &font.to_le_bytes(), &mut item);
      let (after, before) = if round { (4.0f32, 1.0f32) } else { (3.0, 4.0) };
      put(136, &after.to_le_bytes(), &mut item);
      put(140, &before.to_le_bytes(), &mut item);
      put(144, &3.2f32.to_le_bytes(), &mut item);
      put(
         148,
         &(if round { font * 0.25 } else { 0.0 }).to_le_bytes(),
         &mut item,
      );
   }
   Some(item)
}

unsafe extern "C" fn extras_detour<const COPY: usize>(
   out: *mut u8,
   builder: *mut u8,
   model: usize,
   start: usize,
   end: usize,
   theme: usize,
   font: usize,
) -> *mut u8 {
   let original = EXTRAS[COPY]
      .get()
      .copied()
      .expect("mention extras original");
   let picture = (model != 0 && font != 0 && active())
      .then(|| unsafe {
         mentioned_user(model, start)
            .map(|user| (user, 0, true))
            .or_else(|| {
               mentioned_role(model, start).map(|role| (role, end.saturating_sub(start), false))
            })
      })
      .flatten();
   if let (Some((id, at, round)), Some(layout)) =
      (picture, AVATAR_LAYOUTS.get().and_then(|all| all.get(COPY)))
      && let Some(url) = avatar_of(id)
   {
      let size: f32 = unsafe { read(font, 0x10) };
      if size.is_finite()
         && size > 0.0
         && size < 200.0
         && let Some(item) = unsafe { avatar_item(layout, &url, size, at, round) }
      {
         unsafe {
            let inline = std::mem::transmute::<usize, InlineFn>(layout.inline);
            let mut moved = [0u8; BUILDER_BYTES];
            inline(moved.as_mut_ptr(), builder, item.as_ptr());
            std::ptr::copy_nonoverlapping(moved.as_ptr(), builder, BUILDER_BYTES);
         }
      }
   }
   unsafe { original(out, builder, model, start, end, theme, font) }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn red() -> Look {
      Look {
         tint: Some(0xFFFF_0000),
         ..Look::default()
      }
   }

   #[test]
   fn the_background_takes_the_name_color_only_where_discord_draws_one() {
      let color = [0.5f32, 0.6, 0.7, 1.0];
      let bytes = |parts: [f32; 4]| unsafe { std::mem::transmute::<[f32; 4], [u8; 16]>(parts) };
      let drawn = |present: u32| {
         let mut run = [0u32; 12];
         run[7] = present;
         unsafe { fill_behind(run.as_mut_ptr().cast(), 0x1C, bytes(color)) };
         run
      };
      assert_eq!(drawn(0), [0; 12]);
      let run = drawn(1);
      assert_eq!(run[7..12], [
         1,
         0.5f32.to_bits(),
         0.6f32.to_bits(),
         0.7f32.to_bits(),
         ROLE_FILL.to_bits()
      ]);
      assert_eq!(run[..7], [0; 7]);
   }

   #[test]
   fn another_server_asks_again_only_for_people_on_screen() {
      let mut looks = Looks::default();
      let start = Instant::now();
      for user in [1, 2] {
         assert!(looks.ask(user).1);
         let round = looks.round_of(user).expect("asked");
         assert!(looks.answer(user, round, red()));
      }
      looks.drawn.note(1, start);
      looks.drawn.note(2, start + Duration::from_secs(5));
      assert_eq!(looks.ask_shown_again(start + Duration::from_secs(5)), [2]);
      assert_eq!(looks.ask(2), (Some(red()), false));
      let round = looks.round_of(2).expect("asked again");
      assert!(!looks.answer(2, round, red()));
      assert_eq!(looks.ask(1), (Some(red()), true));
   }

   #[test]
   fn all_group_titles_of_one_picture_share_one_wait() {
      let start = Instant::now();
      let first = header_deadline(None, start);
      assert_eq!(first, start + HEADER_WAIT);
      assert_eq!(
         header_deadline(Some(first), start + Duration::from_millis(40)),
         first
      );
      let later = start + Duration::from_secs(1);
      assert_eq!(header_deadline(Some(first), later), later + HEADER_WAIT);
   }

   #[test]
   fn a_taken_color_asks_for_a_redraw() {
      let mut looks = Looks::default();
      assert_eq!(looks.ask(7), (None, true));
      assert_eq!(looks.ask(7), (None, false));
      assert!(looks.answer(7, 1, red()));
      looks.outdate(7);
      assert_eq!(looks.ask(7), (Some(red()), true));
      assert!(looks.answer(7, 2, Look::default()));
      assert_eq!(looks.ask(7), (Some(Look::default()), false));
   }

   #[test]
   fn only_people_who_were_shown_are_asked_about_again() {
      let mut looks = Looks::default();
      assert!(!looks.ask_again(7));
      looks.ask(7);
      assert!(looks.ask_again(7));
      let round = looks.round_of(7).unwrap();
      assert!(looks.answer(7, round, red()));
      assert!(looks.ask_again(7));
      assert_eq!(looks.ask(7), (Some(red()), false));
      let round = looks.round_of(7).unwrap();
      assert!(!looks.answer(7, round, red()));
   }

   #[test]
   fn a_late_answer_never_replaces_a_newer_question() {
      let mut looks = Looks::default();
      looks.ask(7);
      let old = looks.round_of(7).unwrap();
      looks.outdate(7);
      looks.ask(7);
      assert!(!looks.answer(7, old, red()));
      let new = looks.round_of(7).unwrap();
      assert!(looks.answer(7, new, red()));
   }
}
