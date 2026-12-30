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
   GroupOfMember,
   ITEM_BYTES,
   ITEM_TAIL,
   LINK_BYTES,
   LINK_ID,
   LINK_TAG,
   LINK_TO_PERSON,
   LINKS_LEN,
   LINKS_PTR,
   MOST_AVATAR_COPIES,
   MOST_ITEM_BYTES,
   MOST_ROLE_COLORS,
   MentionAvatar,
   MentionColor,
   MentionInComposer,
   PictureScale,
   ROLE_COLORS_LEN,
   TextCopy,
   TextRun,
   group_of_member,
   mention_avatar,
   mention_color,
   mention_in_composer,
};

use crate::{
   cache::{
      Drawn,
      batch,
   },
   detour::{
      Original,
      function_at,
   },
   gpui,
   host::Parts,
   located::{
      self,
      LazyMap,
      OrWarn,
   },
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

type ColorCall =
   unsafe extern "C" fn(*mut u8, *const u8, *const u8, *const u8, *const u8) -> *mut u8;
type SpanAtCall = unsafe extern "C" fn(*mut u8, *const u8, usize) -> *mut u8;
type RunStyleCall = unsafe extern "C" fn(*mut u8, *const u8, usize, usize, usize) -> usize;
type PairCall = unsafe extern "C" fn(*mut u8, *const u8) -> *mut u8;
type UserMentionCall = unsafe extern "C" fn(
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
type RgbCall = unsafe extern "C" fn(*mut u8, *const u8, u32, u32) -> *mut u8;

const ENTRY_LIMIT: usize = 2048;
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
      if self.entries.len() >= ENTRY_LIMIT {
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

   fn request_anew(&mut self, user: u64) -> bool {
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
         .filter(|&user| self.request_anew(user))
         .collect()
   }
}

static COLOR: Original<ColorCall> = Original::new();
static SPAN_AT: Original<SpanAtCall> = Original::new();
static RUN_STYLE: Original<RunStyleCall> = Original::new();
static RGB: Original<RgbCall> = Original::new();
static LAYOUT: OnceLock<MentionColor> = OnceLock::new();
static PAIR: Original<PairCall> = Original::new();
static USER_MENTION: Original<UserMentionCall> = Original::new();
static CACHE: LazyLock<Mutex<Looks>> = LazyLock::new(Mutex::default);
static ASKED: Queue = Queue::new("velacord-mention-colors", wanted_draws);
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

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::get("mention_color::text_color", || mention_color(ix));
   let Some(found) = found.or_warn("mention colors", "") else {
      return;
   };
   RGB.point_at(found.rgb);
   LAYOUT.get_or_init(|| found);
   install_text(image, &found);
   install_groups(image, ix);
   install_composer(image, ix);
   install_avatars(image, ix);
}

fn install_text(image: &Image<'static>, found: &MentionColor) {
   let func = found.func;
   let hook_color =
      || unsafe { COLOR.at_entry(image, func, detour, "mention colors: hook failed") };
   if let Some(span_at) = found.span_at {
      let what = "mention colors: span hook failed";
      if unsafe { SPAN_AT.at_entry(image, span_at, span_at_detour, what) } && hook_color() {
         log::info!("mention colors: hooked @ {func:#x}, spans @ {span_at:#x}");
      }
   } else if let Some(TextRun { style, fill, .. }) = found.run {
      let what = "mention colors: text run hook failed";
      if unsafe { RUN_STYLE.at_entry(image, style, run_style_detour, what) } && hook_color() {
         log::info!("mention colors: hooked @ {func:#x}, text runs @ {style:#x}, fill {fill:x?}");
         install_gradient(image, found);
      }
   } else {
      log::warn!("mention colors: the span lookup is inlined, mentions keep their own text color");
   }
}

type GradientCall = unsafe extern "C" fn(*mut u8, *const u8, *const u8) -> *mut u8;

const NO_GRADIENT: usize = usize::MAX;
const FAKE_SPAN_BYTES: usize = 0x100;

static GRADIENT: Original<GradientCall> = Original::new();

fn install_gradient(image: &Image<'static>, found: &MentionColor) {
   let Some(gradient) = found.gradient else {
      return log::warn!("mention colors: role gradients not found, user mentions keep one color");
   };
   let fits = |offset: isize, bytes| {
      usize::try_from(offset).is_ok_and(|offset| offset + bytes <= FAKE_SPAN_BYTES)
   };
   if !fits(found.kind, 4) || !fits(gradient.colors, 16) {
      return log::warn!(
         "mention colors: role gradients have an unknown layout, user mentions keep one color"
      );
   }
   let what = "mention colors: gradient hook failed";
   if unsafe { GRADIENT.at_entry(image, gradient.func, gradient_detour, what) } {
      log::info!("mention colors: role gradients @ {:#x}", gradient.func);
   }
}

fn gradient_colors(span: *const u8) -> Option<Vec<u32>> {
   let run = LAYOUT.get()?.run?;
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
   let original = GRADIENT.function();
   let result = unsafe { original(out, cx, span) };
   if out.is_null()
      || span.is_null()
      || !active()
      || unsafe { read::<usize>(out as usize, 0) } != NO_GRADIENT
   {
      return result;
   }
   let layout = LAYOUT.wait();
   let (Some(colors), Some(found)) = (gradient_colors(span), layout.gradient) else {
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

type GroupCall = unsafe extern "C" fn(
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
type ThemeCall = unsafe extern "C" fn(usize) -> usize;

static GROUP: Original<GroupCall> = Original::new();
static GROUP_LAYOUT: OnceLock<GroupOfMember> = OnceLock::new();
static GROUP_ROLES: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());
const MOST_GROUP_ROLES: usize = 512;

fn remember_group(role: u64) {
   let mut roles = locked(&GROUP_ROLES);
   if roles.len() >= MOST_GROUP_ROLES {
      roles.clear();
   }
   roles.insert(role);
}

fn redraw_groups(changed: impl IntoIterator<Item = u64>) {
   let roles = locked(&GROUP_ROLES);
   if changed.into_iter().any(|id| roles.contains(&id)) {
      crate::members::rows_cache::mark_groups();
   }
}

fn install_groups(image: &Image<'static>, ix: &LazyMap<'_>) {
   const WHAT: &str = "mention colors: member groups";

   let composer = located::get("mention_color::composer", || mention_in_composer(ix));
   let group = composer.or_warn(WHAT, "").and_then(|composer| {
      let group = located::get("mention_color::member_header", || {
         group_of_member(ix, composer.colors)
      });
      group.or_warn(WHAT, "")
   });
   let what = "mention colors: group hook failed";
   if let Some(group) = group
      && unsafe { GROUP.at_entry(image, group.header, group_detour, what) }
   {
      redraw::watch(Target::MemberGroups);
      GROUP_LAYOUT.get_or_init(|| group);
      log::info!("mention colors: member groups hooked @ {:#x}", group.header);
   }
}

unsafe fn header_slot(cx: usize) -> Option<*mut u32> {
   let layout = GROUP_LAYOUT.get()?;
   let theme = unsafe { std::mem::transmute::<usize, ThemeCall>(layout.theme)(cx) };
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
   let original = GROUP.function();
   redraw::capture_listed(Target::MemberGroups);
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

fn install_composer(image: &Image<'static>, ix: &LazyMap<'_>) {
   let found = located::get("mention_color::composer", || mention_in_composer(ix));
   let Some(MentionInComposer { colors, user, .. }) = found.or_warn("mention colors: composer", "")
   else {
      return;
   };
   let Some(user) = user else {
      return log::info!("mention colors: a mention keeps its normal color while it is typed");
   };
   let colors_failed = "mention colors: composer colors hook failed";
   let mention_failed = "mention colors: can't follow mentions in the message box";
   let hooked = unsafe {
      PAIR.at_entry(image, colors, pair_detour, colors_failed)
         && USER_MENTION.at_entry(image, user, user_mention_detour, mention_failed)
   };
   if hooked {
      log::info!("mention colors: composer hooked @ {user:#x}, colors @ {colors:#x}");
   }
}

fn redraw_mentions() {
   redraw::redraw_somehow(&[
      Target::Messages,
      Target::Channels,
      Target::Voice,
      Target::Members,
      Target::MemberGroups,
   ]);
}

fn active() -> bool {
   phoenix_runtime::wasm_decorates(Decoration::MentionName)
}

pub fn redecorate(user: Option<u64>) {
   if let Some(user) = user
      && active()
      && ASKED.is_running()
   {
      let asked = locked(&CACHE).request_anew(user);
      if asked {
         ASKED.send(user);
      }
      return;
   }
   if user.is_none() && active() && ASKED.is_running() {
      let asked = locked(&CACHE).ask_shown_again(Instant::now());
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
      let mut cache = locked(&CACHE);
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
   redraw_mentions();
}

fn wanted_draws(first: u64, waiting: &mpsc::Receiver<u64>) {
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
      redraw_mentions();
   }
   if !busy.is_empty() {
      request_anew(busy);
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

   let looks = || locked(&CACHE);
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

fn request_anew(users: Vec<u64>) {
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
      let mut cache = locked(&CACHE);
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
   let mut cache = locked(&CACHE);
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
   unsafe { link_at(model, pos, LINK_TO_PERSON) }.map(|link| unsafe { read::<u64>(link, LINK_ID) })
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
   let original = COLOR.function();
   let result = unsafe { original(out, theme, context, fallback, span) };
   let (last, model, pos) = LAST.get();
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
   let Some(rgb) = RGB.known() else {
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
   let rgb = RGB.known()?;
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
   let original = USER_MENTION.function();
   let _user = ForNow::set(&COMPOSER_USER, a2 as u64);
   unsafe { original(out, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11) }
}

unsafe extern "C" fn pair_detour(out: *mut u8, cx: *const u8) -> *mut u8 {
   let original = PAIR.function();
   let result = unsafe { original(out, cx) };
   let user = COMPOSER_USER.get();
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
   let original = SPAN_AT.function();
   LAST.set((out as usize, model as usize, pos));
   unsafe { original(out, model, pos) }
}

unsafe extern "C" fn run_style_detour(
   out: *mut u8,
   span: *const u8,
   flat: usize,
   theme: usize,
   fallback: usize,
) -> usize {
   let run = LAYOUT.wait().run;
   if let Some(run) = run.filter(|_| !span.is_null()) {
      let held = |offset: isize| unsafe { span.offset(offset).cast::<usize>().read_unaligned() };
      LAST.set((span as usize, held(run.model), held(run.start)));
   }
   COLORED.set(None);
   let result = unsafe { RUN_STYLE.function()(out, span, flat, theme, fallback) };
   LAST.set((0, 0, 0));
   if let (Some(fill), Some(color)) = (run.and_then(|run| run.fill), COLORED.take())
      && !out.is_null()
   {
      unsafe { fill_behind(out, fill, color) };
   }
   result
}

type ExtrasCall =
   unsafe extern "C" fn(*mut u8, *mut u8, usize, usize, usize, usize, usize) -> *mut u8;
type InlineCall = unsafe extern "C" fn(*mut u8, *mut u8, *const u8) -> *mut u8;
type SourceCall = unsafe extern "C" fn(*mut u8, *mut [usize; 3], u8, f32) -> *mut u8;
type ScaleCall = unsafe extern "C" fn(f32) -> f32;
type FixedCall = unsafe extern "C" fn() -> bool;
type ReadScaleCall = unsafe extern "C" fn(usize) -> f32;
type CopyCall = unsafe extern "C" fn(*mut u8, *const u8, usize) -> *mut u8;
type ConvertCall = unsafe extern "C" fn(*mut u8, *mut [usize; 3]) -> *mut u8;

const BUILDER_BYTES: usize = 168;
const ROLE_LINK: u32 = 7;
const ROLE_ID: usize = 32;
const AVATAR_ID: &str = "mention-avatar";

static EXTRAS: [Original<ExtrasCall>; MOST_AVATAR_COPIES] =
   [const { Original::new() }; MOST_AVATAR_COPIES];
static AVATAR_LAYOUTS: OnceLock<Vec<MentionAvatar>> = OnceLock::new();
const EXTRAS_DETOURS: [ExtrasCall; MOST_AVATAR_COPIES] = [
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

fn install_avatars(image: &Image<'static>, ix: &LazyMap<'_>) {
   const WHAT: &str = "pictures in mentions";

   let found = located::get("mention_color::avatar_extras_all", || mention_avatar(ix));
   let Some(found) = found.or_warn(WHAT, "") else {
      return;
   };
   if found.is_empty() || found.len() > MOST_AVATAR_COPIES || !found.iter().all(fits) {
      return log::warn!(
         "{WHAT}: {} mention extras with an unknown layout",
         found.len()
      );
   }
   let layouts = AVATAR_LAYOUTS.get_or_init(|| found);
   let what = "mention colors: avatar hook failed";
   let copies = EXTRAS.iter().zip(EXTRAS_DETOURS).zip(layouts);
   let hooked = copies.filter(|&((original, own), layout)| unsafe {
      original.at_entry(image, layout.extras, own, what)
   });
   log::info!(
      "{WHAT} hooked in {} of {} copies, {}-byte items",
      hooked.count(),
      layouts.len(),
      layouts[0].item
   );
}

fn owned_string(text: &str) -> Option<[usize; 3]> {
   let Parts { cap, ptr, len } = gpui::host_copy(text.as_bytes())?;
   Some([cap, ptr, len])
}

unsafe fn scaled(scale: PictureScale, font: f32) -> f32 {
   match scale {
      PictureScale::Whole(func) => unsafe { function_at::<ScaleCall>(func)(font) },
      PictureScale::Parts {
         fixed,
         read,
         screen,
         zoom,
      } => {
         let read = unsafe { std::mem::transmute::<usize, ReadScaleCall>(read) };
         let size = font * unsafe { read(screen) };
         if unsafe { function_at::<FixedCall>(fixed)() } {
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
         unsafe { function_at::<ConvertCall>(func)(out, &raw mut owned) };
      },
      TextCopy::Borrowed(func) => {
         unsafe { function_at::<CopyCall>(func)(out, text.as_ptr(), text.len()) };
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
      let source = std::mem::transmute::<usize, SourceCall>(layout.source);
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
   let original = EXTRAS[COPY].function();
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
            let inline = std::mem::transmute::<usize, InlineCall>(layout.inline);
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
      assert!(!looks.request_anew(7));
      looks.ask(7);
      assert!(looks.request_anew(7));
      let round = looks.round_of(7).unwrap();
      assert!(looks.answer(7, round, red()));
      assert!(looks.request_anew(7));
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
