use std::{
   collections::{
      BTreeSet,
      HashMap,
      HashSet,
   },
   ffi::c_void,
   mem::MaybeUninit,
   ops::{
      Deref,
      DerefMut,
   },
   ptr,
   slice,
   str,
   sync::{
      Arc,
      Condvar,
      LazyLock,
      Mutex,
      MutexGuard,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicU64,
         AtomicUsize,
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
use phoenix_runtime::{
   Align,
   ButtonStyle,
   ChoiceSpec,
   DialogSize,
   IconSpec,
   Lead,
   ListItem,
   PageEvent,
   PageKind,
   PageNode,
   Person,
   SelectEntry,
   SliderMark,
   TextStyle,
   highlight::{
      self,
      JsonKind,
      Kind,
   },
   js::At,
};
#[cfg(arm64_desktop)]
use phoenix_sigs::locate::{
   gpui_layout::DivLayout,
   modal,
};
use phoenix_sigs::{
   layout,
   locate::{
      fields::{
         FieldLayout,
         Placeholders,
         ValueArg,
      },
      modal::{
         Dismiss,
         ModalLayout,
      },
      scale_fade::ScaleFadeLayout,
      scroll::VecPush,
      settings,
   },
};

use crate::{
   gpui::{
      self,
      BtnSize,
      BtnVariant,
      RawAnyElement,
      RawButton,
      RawDiv,
      RcFnVtbl,
      Scratch,
      SharedString,
      Style,
      W_FULL,
      argb_to_hsla,
      gpui_px,
      intern_str,
   },
   located::LazyIndex,
   os::{
      DesktopOs,
      Os,
   },
   sret_wrap,
};

const MAX_HIGHLIGHT_LINES: usize = 600;
const MONO_FONT: &str = "gg sans mono";

struct SyntaxColors {
   key:     u32,
   string:  u32,
   number:  u32,
   bool_:   u32,
   null:    u32,
   punct:   u32,
   keyword: u32,
   comment: u32,
}

const SYNTAX_DARK: SyntaxColors = SyntaxColors {
   key:     0xFF79_C0FF,
   string:  0xFF7E_E787,
   number:  0xFFFF_A657,
   bool_:   0xFFD2_A8FF,
   null:    0xFFFF_7B72,
   punct:   0xFF8B_949E,
   keyword: 0xFFFF_7B72,
   comment: 0xFF8B_949E,
};

const SYNTAX_LIGHT: SyntaxColors = SyntaxColors {
   key:     0xFF05_50AE,
   string:  0xFF11_6329,
   number:  0xFF95_3800,
   bool_:   0xFF66_39BA,
   null:    0xFFCF_222E,
   punct:   0xFF57_606A,
   keyword: 0xFFCF_222E,
   comment: 0xFF57_606A,
};

fn col_muted() -> u32 {
   crate::mana_theme::color_to_argb(crate::mana_theme::velacord_palette().text_muted)
}

fn col_error() -> u32 {
   crate::mana_theme::color_to_argb(crate::mana_theme::velacord_palette().danger)
}

fn col_ok() -> u32 {
   crate::mana_theme::color_to_argb(crate::mana_theme::velacord_palette().positive)
}

#[derive(Clone)]
pub struct ModalButton {
   pub label:    String,
   pub danger:   bool,
   pub primary:  bool,
   pub on_press: Arc<dyn Fn() + Send + Sync>,
}

pub type OnPress = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct ModalRow {
   pub title:   String,
   pub detail:  Option<String>,
   pub avatar:  Option<String>,
   pub buttons: Vec<ModalButton>,
}

#[derive(Clone)]
pub enum ModalSection {
   Buttons {
      title:   Option<String>,
      buttons: Vec<ModalButton>,
   },
   Text {
      title: Option<String>,
      text:  String,
   },
   Notice {
      title:  String,
      text:   String,
      danger: bool,
   },
   Footer(Vec<ModalButton>),
   Dialog {
      subtitle: Option<String>,
      size:     DialogSize,
   },
   Code {
      title:     Option<String>,
      text:      String,
      monospace: bool,
      highlight: bool,
   },
   Switch {
      id:          String,
      label:       String,
      description: Option<String>,
      checked:     bool,
      on_toggle:   Arc<dyn Fn(bool) + Send + Sync>,
   },
   Field {
      id:          String,
      label:       String,
      description: Option<String>,
      initial:     String,
      multiline:   bool,
      on_change:   Arc<dyn Fn(String) + Send + Sync>,
   },
   Tree {
      page:     u64,
      root:     PageNode,
      on_event: Arc<dyn Fn(PageEvent) + Send + Sync>,
   },
   Select {
      id:          String,
      label:       String,
      description: Option<String>,
      chosen:      String,
      open:        bool,
      checks:      bool,
      toggle:      OnPress,
      options:     Vec<(String, bool, OnPress)>,
   },
   Badges(Vec<(String, Option<u32>)>),
   Rows {
      title:       Option<String>,
      description: Option<String>,
      rows:        Vec<ModalRow>,
      empty:       Option<String>,
   },
   AddField {
      id:          String,
      placeholder: &'static str,
      on_change:   Arc<dyn Fn(String) + Send + Sync>,
      add:         ModalButton,
   },
}

#[derive(Clone)]
pub struct PageModalSpec {
   pub title:    String,
   pub sections: Vec<ModalSection>,
}

pub struct Choice {
   picked: Mutex<Option<i32>>,
   done:   Condvar,
}

impl Choice {
   const fn new() -> Self {
      Self {
         picked: Mutex::new(None),
         done:   Condvar::new(),
      }
   }

   pub fn pick(&self, index: i32) {
      let mut picked = self.picked.lock().unwrap_or_else(PoisonError::into_inner);
      if picked.is_none() {
         *picked = Some(index);
      }
      drop(picked);
      self.done.notify_all();
   }

   pub fn wait(&self, timeout: Duration) -> Option<i32> {
      let picked = self.picked.lock().unwrap_or_else(PoisonError::into_inner);
      let (picked, _) = self
         .done
         .wait_timeout_while(picked, timeout, |picked| picked.is_none())
         .unwrap_or_else(PoisonError::into_inner);
      *picked
   }
}

pub struct ChoiceOption {
   pub label:  String,
   pub danger: bool,
}

#[derive(Clone)]
struct CodeEditorModal {
   plugin:       String,
   pending_init: Option<String>,
   status:       FieldStatus,
   excerpt:      Option<Excerpt>,
   preview:      Option<Arc<CodeLines>>,
   under:        Option<(u64, PageModalSpec)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Excerpt {
   first: usize,
   text:  String,
   caret: Option<(usize, usize)>,
}

impl Excerpt {
   const AROUND: usize = 2;

   fn of(code: &str, at: At) -> Option<Self> {
      let lines: Vec<&str> = code
         .split('\n')
         .map(|line| line.trim_end_matches('\r'))
         .collect();
      let (first, last, caret) = match at {
         At::Line { line, column } => {
            let first = line.saturating_sub(Self::AROUND).max(1);
            (
               first,
               (line + Self::AROUND).min(lines.len()),
               Some((line, column)),
            )
         },
         At::End => {
            let last = lines.iter().rposition(|line| !line.trim().is_empty())? + 1;
            (last.saturating_sub(Self::AROUND).max(1), last, None)
         },
         At::Nowhere => return None,
      };
      Some(Self {
         first,
         text: lines.get(first - 1..last)?.join("\n"),
         caret,
      })
   }
}

#[derive(Clone)]
enum FieldStatus {
   Idle,
   Working(String),
   Failed(String),
}

impl FieldStatus {
   fn line(&self) -> Option<(&str, u32)> {
      match self {
         Self::Idle => None,
         Self::Working(msg) => Some((msg, col_ok())),
         Self::Failed(msg) => Some((msg, col_error())),
      }
   }
}

#[derive(Clone)]
pub struct SettingField {
   pub plugin: String,
   pub key:    String,
   pub title:  String,
   pub then:   Option<Arc<dyn Fn() + Send + Sync>>,
}

#[derive(Clone)]
pub struct Prompt {
   pub title:     String,
   pub on_submit: Arc<dyn Fn(String) + Send + Sync>,
}

#[derive(Clone)]
enum FieldTarget {
   Install,
   Setting(SettingField),
   Prompt(Prompt),
}

#[derive(Clone)]
struct InstallUrlModal {
   target:       FieldTarget,
   pending_init: Option<String>,
   status:       FieldStatus,
   under:        Option<(u64, PageModalSpec)>,
}

#[derive(Clone)]
enum ActiveModal {
   Page {
      id:   u64,
      spec: PageModalSpec,
   },
   Choice {
      spec:   PageModalSpec,
      choice: Arc<Choice>,
      under:  Option<(u64, PageModalSpec)>,
   },
   CodeEditor(CodeEditorModal),
   InstallUrl(InstallUrlModal),
}

enum Snapshot {
   Page(PageModalSpec),
   Choice(PageModalSpec),
   CodeEditor(CodeEditorModal),
   InstallUrl(InstallUrlModal),
}

type RawModal = Scratch<{ layout::SCRATCH_CAP }>;
type RawTextInput = Scratch<{ layout::SCRATCH_CAP }>;
type RawTextArea = Scratch<{ layout::SCRATCH_CAP }>;
type RawDeferred = Scratch<0x40>;
type RawScaleFade = Scratch<{ layout::SCALE_FADE_CAP }>;

#[repr(C, align(8))]
#[derive(Clone, Copy)]
struct RawEntity {
   id_lo: u32,
   id_hi: u32,
   rest:  [u64; 3],
}
const _: () = assert!(size_of::<RawEntity>() == layout::ENTITY);

#[repr(C)]
struct RawVecAny {
   cap: usize,
   ptr: *mut RawAnyElement,
   len: usize,
}

type OverlayRenderFn = unsafe extern "C" fn(
   sret: *mut RawVecAny,
   a1: usize,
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
) -> *mut RawVecAny;

static OVERLAY_ARGS: AtomicUsize = AtomicUsize::new(5);

static OVERLAY_SCOPE: OnceLock<phoenix_sigs::locate::modal::Scope> = OnceLock::new();

type VecPushAnyFn = unsafe extern "C" fn(*mut RawVecAny, *mut RawAnyElement);
type GrowFn = unsafe extern "C" fn(*mut c_void);

type ModalNewFn = unsafe extern "C" fn(*mut RawModal, *const SharedString) -> *mut RawModal;
type ModalIntoAnyFn = unsafe extern "C" fn(*mut RawAnyElement, *mut RawModal) -> *mut RawAnyElement;
type ModalChildDivFn =
   unsafe extern "C" fn(*mut RawModal, *mut RawModal, *mut RawDiv) -> *mut RawModal;
type ModalFooterBtnFn =
   unsafe extern "C" fn(*mut RawModal, *mut RawModal, *mut RawButton) -> *mut RawModal;
type DivIdFn = unsafe extern "C" fn(*mut RawDiv, *mut RawDiv, *const u8, usize) -> *mut RawDiv;

type CxNewFieldFn =
   unsafe extern "C" fn(*mut RawEntity, *mut c_void, *mut c_void) -> *mut RawEntity;
type EntityMapGetFn = unsafe extern "C" fn(*mut c_void, u32, u32) -> *mut c_void;
type TextGetFn =
   unsafe extern "C" fn(*mut SharedString, *const c_void, *const c_void) -> *mut SharedString;
#[repr(C)]
struct RawArcStr {
   ptr: *const u8,
   len: usize,
}

type ArcDropSlowFn = unsafe extern "C" fn(*mut RawArcStr);
type SetValueFn = unsafe extern "C" fn(*mut c_void, *const RawString, *mut c_void, *mut RawContext);
type SetValueWindowlessFn = unsafe extern "C" fn(*mut c_void, *const RawString, *mut RawContext);
type SetValuePromotedFn =
   unsafe extern "C" fn(*mut c_void, *const u8, usize, *mut c_void, *mut RawContext);

#[derive(Clone, Copy)]
enum SetValue {
   Borrowed(SetValueFn),
   Windowless(SetValueWindowlessFn),
   Promoted(SetValuePromotedFn),
}
type UpdateEntityDynFn = unsafe extern "C" fn(
   *mut c_void,
   *const RawEntity,
   *const u8,
   usize,
   *mut c_void,
   *const RcFnVtbl,
);
type EntityDowngradeFn = unsafe extern "C" fn(*mut RawEntity, *const RawEntity) -> *mut RawEntity;
type WeakDropFn = unsafe extern "C" fn(*mut c_void);

#[repr(C)]
struct RawString {
   cap: usize,
   ptr: *const u8,
   len: usize,
}

#[repr(C, align(8))]
struct RawContext {
   app:  *mut c_void,
   weak: RawEntity,
}
type TextInputNewFn =
   unsafe extern "C" fn(*mut RawTextInput, *const RawEntity) -> *mut RawTextInput;
type TextInputIntoAnyFn =
   unsafe extern "C" fn(*mut RawAnyElement, *mut RawTextInput) -> *mut RawAnyElement;
type TextAreaNewFn = unsafe extern "C" fn(*mut RawTextArea, *const RawEntity) -> *mut RawTextArea;
type TextAreaIntoAnyFn =
   unsafe extern "C" fn(*mut RawAnyElement, *mut RawTextArea) -> *mut RawAnyElement;
type ListenerPushFn = unsafe extern "C" fn(*mut c_void, *mut u8, *const RcFnVtbl);
type IsHoveredFn = unsafe extern "C" fn(*const c_void, *const c_void) -> bool;
type AnimationFrameFn = unsafe extern "C" fn(*mut c_void, *mut c_void);
type ScaleFadeIntoAnyFn = unsafe extern "C" fn(
   *mut RawAnyElement,
   *mut RawScaleFade,
   *const c_void,
) -> *mut RawAnyElement;

struct ScaleFadeSymbols {
   into_any:   ScaleFadeIntoAnyFn,
   caller_loc: *const c_void,
   layout:     ScaleFadeLayout,
}

type DeferredIntoAnyFn = unsafe extern "C" fn(
   *mut RawAnyElement,
   *mut RawDeferred,
   *const c_void,
) -> *mut RawAnyElement;

struct DeferredSymbols {
   into_any: DeferredIntoAnyFn,
   priority: usize,
}

struct ModalSymbols {
   vec_push_any:        VecPush,
   modal_new:           ModalNewFn,
   modal_into_any:      ModalIntoAnyFn,
   modal_child_div:     ModalChildDivFn,
   modal_footer_button: ModalFooterBtnFn,
   div_id:              DivIdFn,
   layout:              ModalLayout,
}

struct DismissSymbols {
   push:                 VecPush,
   is_hovered:           IsHoveredFn,
   interactivity:        usize,
   mouse_down_listeners: usize,
   propagate_event:      usize,
   #[cfg(x86_desktop)]
   button:               usize,
}

type DismissBuildFn = unsafe extern "C" fn(*mut u8, *const u8, usize, u8, *const u8);
type DismissRegisterFn = unsafe extern "C" fn(*mut u8, *mut c_void, *mut c_void);

struct DismissStack {
   build:    DismissBuildFn,
   register: DismissRegisterFn,
   kind:     u8,
   theirs:   usize,
   ours:     &'static RcFnVtbl,
}

struct TextFieldSymbols {
   cx_new_single:       CxNewFieldFn,
   cx_new_multiline:    CxNewFieldFn,
   entity_map_get:      EntityMapGetFn,
   text_get:            TextGetFn,
   arc_drop_slow:       ArcDropSlowFn,
   set_value:           SetValue,
   update_entity_dyn:   UpdateEntityDynFn,
   entity_downgrade:    EntityDowngradeFn,
   weak_drop:           WeakDropFn,
   text_input_new:      TextInputNewFn,
   text_input_into_any: TextInputIntoAnyFn,
   text_area_new:       TextAreaNewFn,
   text_area_into_any:  TextAreaIntoAnyFn,
   layout:              FieldLayout,
}

unsafe impl Send for ModalSymbols {}
unsafe impl Sync for ModalSymbols {}
unsafe impl Send for TextFieldSymbols {}
unsafe impl Sync for TextFieldSymbols {}
unsafe impl Send for DismissSymbols {}
unsafe impl Sync for DismissSymbols {}
unsafe impl Send for ScaleFadeSymbols {}
unsafe impl Sync for ScaleFadeSymbols {}

static ORIG_OVERLAY_RENDER: OnceLock<OverlayRenderFn> = OnceLock::new();

type SettingsLayerFn = unsafe extern "C" fn(
   *mut RawAnyElement,
   *mut c_void,
   *mut c_void,
   *mut c_void,
) -> *mut RawAnyElement;
static ORIG_SETTINGS_LAYER: OnceLock<SettingsLayerFn> = OnceLock::new();
static IN_SETTINGS: AtomicBool = AtomicBool::new(false);
static SETTINGS_AT: AtomicU64 = AtomicU64::new(0);
const SETTINGS_RECENT_MS: u64 = 500;
static RECHECK: AtomicBool = AtomicBool::new(false);

static MODAL_SYM: OnceLock<ModalSymbols> = OnceLock::new();
static DEFERRED_SYM: OnceLock<DeferredSymbols> = OnceLock::new();
static FIELD_SYM: OnceLock<TextFieldSymbols> = OnceLock::new();
static DISMISS_SYM: OnceLock<DismissSymbols> = OnceLock::new();
static DISMISS_STACK: OnceLock<DismissStack> = OnceLock::new();
static ANIMATION_FRAME: OnceLock<AnimationFrameFn> = OnceLock::new();
static SCALE_FADE: OnceLock<ScaleFadeSymbols> = OnceLock::new();
static PUMP_RUNNING: AtomicBool = AtomicBool::new(false);
static PRESS_IN_CARD: AtomicBool = AtomicBool::new(false);
static WINDOW_VAL_OFFSET: AtomicUsize = AtomicUsize::new(0);
static HITBOX_BEHAVIOR: AtomicUsize = AtomicUsize::new(0);
const BLOCK_MOUSE: u8 = 1;

const ABOVE_PAGE: usize = 0x3FF;

const MODAL_SCALE_FROM: f32 = 0.90;
const OPEN_STIFFNESS: f32 = 1000.0;
const OPEN_DAMPING: f32 = 48.0;
const CLOSE_STIFFNESS: f32 = 1200.0;
const CLOSE_DAMPING: f32 = 80.0;
const SETTLE_POS: f32 = 0.0004;
const SETTLE_VEL: f32 = 0.01;
const MAX_TRANSITION_SECS: f32 = 0.45;
const FALLBACK_TICK: Duration = Duration::from_millis(16);

#[derive(Clone, Copy)]
struct Transition {
   started:   Instant,
   from:      f32,
   vel0:      f32,
   target:    f32,
   stiffness: f32,
   damping:   f32,
}

impl Transition {
   const fn open(now: Instant) -> Self {
      Self::open_from(0.0, 0.0, now)
   }

   const fn open_from(from: f32, vel0: f32, now: Instant) -> Self {
      Self {
         started: now,
         from,
         vel0,
         target: 1.0,
         stiffness: OPEN_STIFFNESS,
         damping: OPEN_DAMPING,
      }
   }

   const fn close_from(from: f32, vel0: f32, now: Instant) -> Self {
      Self {
         started: now,
         from,
         vel0,
         target: 0.0,
         stiffness: CLOSE_STIFFNESS,
         damping: CLOSE_DAMPING,
      }
   }

   fn sample(&self, now: Instant) -> (f32, f32, bool) {
      let t = now.saturating_duration_since(self.started).as_secs_f32();
      if t >= MAX_TRANSITION_SECS {
         return (self.target, 0.0, true);
      }
      let d0 = self.from - self.target;
      let k = self.stiffness;
      let c = self.damping;
      let delta = c.mul_add(c, -4.0 * k);
      let (disp, vel) = if delta < 0.0 {
         let alpha = 0.5 * c;
         let wd = (-delta).sqrt() * 0.5;
         let b = alpha.mul_add(d0, self.vel0) / wd;
         let decay = (-alpha * t).exp();
         let (sin, cos) = (wd * t).sin_cos();
         let disp = decay * d0.mul_add(cos, b * sin);
         let vel = decay
            * b.mul_add(wd, -(alpha * d0))
               .mul_add(cos, (-d0).mul_add(wd, -(alpha * b)) * sin);
         (disp, vel)
      } else if delta > 0.0 {
         let root = delta.sqrt();
         let r1 = f32::midpoint(-c, root);
         let r2 = f32::midpoint(-c, -root);
         let c1 = (-r2).mul_add(d0, self.vel0) / (r1 - r2);
         let c2 = d0 - c1;
         let e1 = (r1 * t).exp();
         let e2 = (r2 * t).exp();
         (c1.mul_add(e1, c2 * e2), (c1 * r1).mul_add(e1, c2 * r2 * e2))
      } else {
         let alpha = 0.5 * c;
         let b = alpha.mul_add(d0, self.vel0);
         let decay = (-alpha * t).exp();
         let disp = decay * b.mul_add(t, d0);
         let vel = decay * (-alpha * b).mul_add(t, alpha.mul_add(-d0, b));
         (disp, vel)
      };
      if disp.abs() <= SETTLE_POS && vel.abs() <= SETTLE_VEL {
         (self.target, 0.0, true)
      } else {
         (self.target + disp, vel, false)
      }
   }
}

struct RenderFrame {
   snapshot:    Snapshot,
   progress:    f32,
   animating:   bool,
   interactive: bool,
   instance_id: u64,
}

struct ModalState {
   active:      Option<ActiveModal>,
   closing:     Option<ActiveModal>,
   transition:  Option<Transition>,
   instance_id: u64,
}

impl ModalState {
   const fn empty() -> Self {
      Self {
         active:      None,
         closing:     None,
         transition:  None,
         instance_id: 0,
      }
   }

   const fn is_visible(&self) -> bool {
      self.active.is_some() || self.closing.is_some()
   }

   fn sample_current(&self, now: Instant) -> (f32, f32) {
      match self.transition {
         Some(tr) => {
            let (pos, vel, _) = tr.sample(now);
            (pos, vel)
         },
         None if self.active.is_some() => (1.0, 0.0),
         None => (0.0, 0.0),
      }
   }

   fn open(&mut self, modal: ActiveModal, now: Instant) {
      if self.active.is_none() {
         if let Some(tr) = self.transition {
            let (pos, vel, _) = tr.sample(now);
            self.transition = Some(Transition::open_from(pos, vel, now));
         } else {
            self.transition = Some(Transition::open(now));
         }
      }
      self.instance_id = self.instance_id.wrapping_add(1).max(1);
      self.closing = None;
      self.active = Some(modal);
   }

   fn close(&mut self, now: Instant) -> bool {
      let Some(taken) = self.active.take() else {
         return false;
      };
      if let Some(restored) = uncover(&taken) {
         self.active = Some(restored);
         self.closing = None;
      } else {
         let (pos, vel) = self.sample_current(now);
         self.closing = Some(taken);
         self.transition = Some(Transition::close_from(pos, vel, now));
      }
      true
   }

   fn render_frame(&mut self, now: Instant) -> Option<RenderFrame> {
      if let Some(active) = self.active.as_mut() {
         let (progress, animating) = match self.transition {
            Some(tr) => {
               let (pos, _, settled) = tr.sample(now);
               if settled {
                  self.transition = None;
                  (1.0, false)
               } else {
                  (pos, true)
               }
            },
            None => (1.0, false),
         };
         return Some(RenderFrame {
            snapshot: snapshot_modal(active, true),
            progress,
            animating,
            interactive: true,
            instance_id: self.instance_id,
         });
      }
      let closing = self.closing.as_mut()?;
      let (progress, settled) = self.transition.map_or((0.0, true), |tr| {
         let (pos, _, settled) = tr.sample(now);
         (pos, settled)
      });
      if settled {
         self.closing = None;
         self.transition = None;
         return None;
      }
      Some(RenderFrame {
         snapshot: snapshot_modal(closing, false),
         progress,
         animating: true,
         interactive: false,
         instance_id: self.instance_id,
      })
   }
}

fn snapshot_modal(modal: &mut ActiveModal, take_init: bool) -> Snapshot {
   match modal {
      ActiveModal::Page { spec, .. } => Snapshot::Page(spec.clone()),
      ActiveModal::Choice { spec, .. } => Snapshot::Choice(spec.clone()),
      ActiveModal::CodeEditor(ed) => {
         Snapshot::CodeEditor(CodeEditorModal {
            plugin:       ed.plugin.clone(),
            pending_init: if take_init {
               ed.pending_init.take()
            } else {
               None
            },
            status:       ed.status.clone(),
            excerpt:      ed.excerpt.clone(),
            preview:      ed.preview.clone(),
            under:        None,
         })
      },
      ActiveModal::InstallUrl(inst) => {
         Snapshot::InstallUrl(InstallUrlModal {
            target:       inst.target.clone(),
            pending_init: if take_init {
               inst.pending_init.take()
            } else {
               None
            },
            status:       inst.status.clone(),
            under:        None,
         })
      },
   }
}

static MODAL_OPEN: AtomicBool = AtomicBool::new(false);
static NEXT_PAGE_ID: AtomicU64 = AtomicU64::new(1);
static ACTIVE_MODAL: LazyLock<Mutex<ModalState>> = LazyLock::new(|| Mutex::new(ModalState::empty()));

struct ActiveGuard(MutexGuard<'static, ModalState>);

impl Deref for ActiveGuard {
   type Target = ModalState;

   fn deref(&self) -> &Self::Target {
      &self.0
   }
}

impl DerefMut for ActiveGuard {
   fn deref_mut(&mut self) -> &mut Self::Target {
      &mut self.0
   }
}

impl Drop for ActiveGuard {
   fn drop(&mut self) {
      MODAL_OPEN.store(self.0.is_visible(), Ordering::Release);
   }
}

#[cfg(any(x86_desktop, target_os = "macos"))]
pub fn is_open() -> bool {
   MODAL_OPEN.load(Ordering::Acquire)
}

fn active_modal() -> ActiveGuard {
   ActiveGuard(ACTIVE_MODAL.lock().unwrap_or_else(PoisonError::into_inner))
}

pub unsafe fn request_animation_frame(window: *mut c_void, app: *mut c_void) -> bool {
   if let Some(&anim_frame) = ANIMATION_FRAME.get()
      && !window.is_null()
      && !app.is_null()
   {
      unsafe { anim_frame(window, app) };
      return true;
   }
   false
}

fn schedule_next_frame(window: *mut c_void, app: *mut c_void) {
   let requested = unsafe { request_animation_frame(window, app) };
   if requested || PUMP_RUNNING.swap(true, Ordering::AcqRel) {
      return;
   }
   std::thread::spawn(|| {
      loop {
         std::thread::sleep(FALLBACK_TICK);
         let keep_going = active_modal().transition.is_some();
         force_redraw();
         if !keep_going {
            break;
         }
      }
      PUMP_RUNNING.store(false, Ordering::Release);
   });
}

fn wrap_scale_fade(
   child: RawAnyElement,
   progress: f32,
   instance_id: u64,
) -> Result<RawAnyElement, RawAnyElement> {
   let Some(sf) = SCALE_FADE.get() else {
      return Err(child);
   };
   let at = &sf.layout;
   let mut raw = RawScaleFade::zeroed();
   raw.put(at.child, child);
   raw.put(at.opacity_range, [0.0f32, 1.0f32]);
   raw.put(at.label_none, 0xFFu8);
   raw.put(at.element_id + at.element_id_tag_off, at.element_id_tag);
   raw.put(at.element_id + at.element_id_key, instance_id);
   raw.put(
      at.element_id + at.element_id_str,
      SharedString::from_static("velacord-modal-scale"),
   );
   raw.put(at.progress, progress);
   raw.put(at.scale_from, MODAL_SCALE_FROM);
   raw.put(at.origin, 0u32);
   raw.put(at.fade, 1u8);
   if let Some(size_full) = at.size_full {
      raw.put(size_full, 1u8);
   }
   let out = unsafe {
      let mut out = MaybeUninit::<RawAnyElement>::uninit();
      (sf.into_any)(out.as_mut_ptr(), &raw mut raw, sf.caller_loc);
      out.assume_init()
   };
   Ok(out)
}

struct FieldEntities {
   url:    Option<RawEntity>,
   code:   Option<RawEntity>,
   search: Option<RawEntity>,
}

impl FieldEntities {
   const fn slot(&mut self, which: FieldSlot) -> &mut Option<RawEntity> {
      match which {
         FieldSlot::Url => &mut self.url,
         FieldSlot::Code => &mut self.code,
         FieldSlot::Search => &mut self.search,
      }
   }
}

static FIELD_ENTITIES: LazyLock<Mutex<FieldEntities>> = LazyLock::new(|| {
   Mutex::new(FieldEntities {
      url:    None,
      code:   None,
      search: None,
   })
});

struct PageFieldState {
   entity:      RawEntity,
   multiline:   bool,
   placeholder: &'static str,
   seen:        String,
   refill:      bool,
   written:     Option<String>,
}

struct FreeField {
   entity:      RawEntity,
   multiline:   bool,
   placeholder: &'static str,
}

struct PageFields {
   live: HashMap<String, PageFieldState>,
   free: Vec<FreeField>,
}

static PAGE_FIELDS: LazyLock<Mutex<PageFields>> = LazyLock::new(|| {
   Mutex::new(PageFields {
      live: HashMap::new(),
      free: Vec::new(),
   })
});

struct PageSliderState {
   entity: RawEntity,
   set:    [f32; 4],
   seen:   f32,
}

struct PageSliders {
   live: HashMap<String, PageSliderState>,
   free: Vec<RawEntity>,
}

static PAGE_SLIDERS: LazyLock<Mutex<PageSliders>> = LazyLock::new(|| {
   Mutex::new(PageSliders {
      live: HashMap::new(),
      free: Vec::new(),
   })
});

fn left_page(id: &str, page: &str, keys: &HashSet<u32>) -> bool {
   id.strip_prefix(page)
      .is_some_and(|key| !key.parse().is_ok_and(|key| keys.contains(&key)))
}

fn node_keys(node: &PageNode, keys: &mut HashSet<u32>) {
   keys.insert(node.key);
   for child in &node.children {
      node_keys(child, keys);
   }
}

pub fn recycle_replaced(page: u64, root: &PageNode) {
   let mut keys = HashSet::new();
   node_keys(root, &mut keys);
   recycle(page, &keys);
}

pub fn recycle_page(page: u64) {
   recycle(page, &HashSet::new());
}

fn recycle(page: u64, keys: &HashSet<u32>) {
   let page = format!("velacord-tree-{page}-");
   {
      let mut sliders = PAGE_SLIDERS.lock().unwrap_or_else(PoisonError::into_inner);
      let PageSliders { live, free } = &mut *sliders;
      live.retain(|id, slider| {
         let left = left_page(id, &page, keys);
         if left {
            free.push(slider.entity);
         }
         !left
      });
   }
   let mut fields = PAGE_FIELDS.lock().unwrap_or_else(PoisonError::into_inner);
   let PageFields { live, free } = &mut *fields;
   live.retain(|id, field| {
      let left = left_page(id, &page, keys);
      if left {
         free.push(FreeField {
            entity:      field.entity,
            multiline:   field.multiline,
            placeholder: field.placeholder,
         });
      }
      !left
   });
   drop(fields);
}

type PageJob = Box<dyn FnOnce() + Send>;

fn page_work(job: impl FnOnce() + Send + 'static) {
   static WORKER: OnceLock<Option<mpsc::Sender<PageJob>>> = OnceLock::new();
   let worker = WORKER.get_or_init(|| {
      let (tx, rx) = mpsc::channel::<PageJob>();
      std::thread::Builder::new()
         .name("velacord-page-work".to_owned())
         .spawn(move || {
            while let Ok(job) = rx.recv() {
               if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
                  log::error!("desktop modal: a page job panicked");
               }
            }
         })
         .inspect_err(|err| log::warn!("desktop modal: page worker: {err}"))
         .ok()
         .map(|_| tx)
   });
   if let Some(worker) = worker {
      let _ = worker.send(Box::new(job));
   }
}

pub fn clear_page_field(id: &str) {
   if let Some(field) = PAGE_FIELDS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .live
      .get_mut(id)
   {
      field.refill = true;
   }
}

pub fn refill_page_fields() {
   for field in PAGE_FIELDS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .live
      .values_mut()
   {
      field.refill = true;
   }
}

fn ensure_page_field(
   app: *mut c_void,
   window: *mut c_void,
   id: &str,
   multiline: bool,
   placeholder: &'static str,
) -> Option<RawEntity> {
   let spare = {
      let mut fields = PAGE_FIELDS.lock().unwrap_or_else(PoisonError::into_inner);
      if let Some(field) = fields.live.get(id) {
         return Some(field.entity);
      }
      let fits = fields
         .free
         .iter()
         .position(|field| field.multiline == multiline && field.placeholder == placeholder);
      fits.map(|at| fields.free.swap_remove(at).entity)
   };
   let entity = match spare {
      Some(entity) => entity,
      None => unsafe { new_field_entity(app, window, multiline, placeholder) }?,
   };
   {
      let mut fields = PAGE_FIELDS.lock().unwrap_or_else(PoisonError::into_inner);
      fields.live.entry(id.to_owned()).or_insert(PageFieldState {
         entity,
         multiline,
         placeholder,
         seen: String::new(),
         refill: true,
         written: None,
      });
   }
   Some(entity)
}

pub fn prime_page(spec: &PageModalSpec, app: *mut c_void, window: *mut c_void) {
   if app.is_null() || window.is_null() {
      return;
   }
   if FIELD_SYM.get().is_none() {
      log::warn!("desktop modal: field symbols unavailable; plugin page fields stay empty");
      return;
   }
   for section in &spec.sections {
      let ModalSection::Field {
         id,
         initial,
         multiline,
         ..
      } = section
      else {
         continue;
      };
      let Some(entity) = ensure_page_field(app, window, id, *multiline, "") else {
         continue;
      };
      unsafe { set_field_text(app, window, &entity, initial) };
      let mut fields = PAGE_FIELDS.lock().unwrap_or_else(PoisonError::into_inner);
      if let Some(field) = fields.live.get_mut(id) {
         field.refill = false;
         field.written = Some(initial.to_owned());
      }
   }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FieldSlot {
   Url,
   Code,
   Search,
}

pub struct PageField {
   pub element: RawAnyElement,
   pub text:    String,
}

pub fn search_field(app: *mut c_void, window: *mut c_void) -> Option<PageField> {
   const PLACEHOLDER: &str = "Search for a plugin...";
   let tf = FIELD_SYM.get()?;
   let ent = unsafe { ensure_field_entity(app, window, FieldSlot::Search, PLACEHOLDER) }?;
   let text = unsafe { read_field_text(app, &ent) }.unwrap_or_default();
   let element = unsafe { field_element(tf, ent, None, PLACEHOLDER) };
   Some(PageField { element, text })
}

#[derive(Clone)]
enum ModalAction {
   Close,
   PageButton(Arc<dyn Fn() + Send + Sync>),
   Switch(Arc<dyn Fn(bool) + Send + Sync>),
   Select(Vec<OnPress>),
   ListItem(ListPress),
   SaveCode(String),
   CopyCode,
   TogglePreview,
   SubmitInstallUrl,
}

static MODAL_ACTIONS: LazyLock<Mutex<Vec<ModalAction>>> = LazyLock::new(|| Mutex::new(Vec::new()));

fn register_modal_action(action: ModalAction) -> u64 {
   let mut list = MODAL_ACTIONS.lock().unwrap_or_else(PoisonError::into_inner);
   let id = list.len() as u64;
   list.push(action);
   id
}

fn lookup_modal_action(id: u64) -> Option<ModalAction> {
   let list = MODAL_ACTIONS.lock().unwrap_or_else(PoisonError::into_inner);
   usize::try_from(id)
      .ok()
      .and_then(|idx| list.get(idx).cloned())
}

static MODAL_CLOSE_VTBL: RcFnVtbl = RcFnVtbl::for_u64(modal_close_callback as *const c_void);
static MODAL_SWITCH_VTBL: RcFnVtbl = RcFnVtbl::for_u64(modal_switch_callback as *const c_void);
static MODAL_SELECT_VTBL: RcFnVtbl = RcFnVtbl::for_u64(modal_select_callback as *const c_void);
static MODAL_BTN_VTBL: RcFnVtbl = RcFnVtbl::for_u64(modal_button_callback as *const c_void);

static SCRIM_PRESS_VTBL: RcFnVtbl = RcFnVtbl::zst(scrim_press as *const c_void);
static CARD_PRESS_VTBL: RcFnVtbl = RcFnVtbl::zst(card_press as *const c_void);
static SWALLOW_PRESS_VTBL: RcFnVtbl = RcFnVtbl::zst(swallow_press as *const c_void);

static MODAL_PRESS_VTBL: RcFnVtbl = RcFnVtbl::zst(modal_press as *const c_void);
static LIST_PRESS_VTBL: RcFnVtbl = RcFnVtbl::zst(list_press as *const c_void);
static ROW_MENU_AWAY_VTBL: RcFnVtbl = RcFnVtbl::zst(row_menu_away as *const c_void);

pub const PHASE_BUBBLE: u8 = 0;
pub const PHASE_CAPTURE: u8 = 1;

unsafe fn dismiss_modal(_data: *const u8, _window: *mut c_void, _app: *mut c_void) {
   let _ = std::panic::catch_unwind(|| {
      if !close_row_menu() && !crate::layout_edit::escape() {
         close_active();
      }
   });
}

fn register_dismiss(name: &'static str, window: *mut c_void, app: *mut c_void) {
   let Some(stack) = DISMISS_STACK.get() else {
      return;
   };
   let mut config = Scratch::<0x100>::zeroed();
   let closure = Scratch::<0x400>::zeroed();
   unsafe {
      (stack.build)(
         config.as_mut_ptr(),
         name.as_ptr(),
         name.len(),
         stack.kind,
         closure.as_ptr(),
      );
   }
   let (words, _) = config.bytes().as_chunks::<{ size_of::<usize>() }>();
   let slot = words.iter().position(|word| *word == stack.theirs.to_ne_bytes());
   let Some(slot) = slot else {
      return;
   };
   config.put(slot * size_of::<usize>(), ptr::from_ref(stack.ours));
   unsafe { (stack.register)(config.as_mut_ptr(), window, app) };
}

pub fn register_escape(window: *mut c_void, app: *mut c_void) {
   if !window.is_null() && !app.is_null() {
      register_dismiss("velacord-layout", window, app);
   }
}

pub fn install_dismiss(ix: &crate::located::LazyIndex<'_>) {
   let found = crate::located::DISMISS_STACK.get(ix);
   let found = match found {
      Ok(found) => found,
      Err(err) => {
         log::warn!("desktop modal: {err}, Escape closes what modals are drawn over");
         return;
      },
   };
   let read = |offset: usize| {
      unsafe { ptr::with_exposed_provenance::<usize>(found.on_dismiss + offset).read_unaligned() }
   };
   let ours: &'static RcFnVtbl = Box::leak(Box::new(RcFnVtbl {
      drop_in_place: gpui::noop_drop as *const c_void,
      ..RcFnVtbl::sized(dismiss_modal as *const c_void, read(8), read(16))
   }));
   let Ok(build) = sret_wrap(found.build) else {
      log::warn!(
         "desktop modal: no memory for a dismiss stack thunk, Escape closes what modals are drawn \
          over"
      );
      return;
   };
   let stack = unsafe {
      DismissStack {
         build: std::mem::transmute::<usize, DismissBuildFn>(build),
         register: std::mem::transmute::<usize, DismissRegisterFn>(found.register),
         kind: found.kind,
         theirs: found.on_dismiss,
         ours,
      }
   };
   let _ = DISMISS_STACK.set(stack);
   log::info!("desktop modal: modals join mana's dismiss stack (kind {:#x})", found.kind);
}

unsafe fn scrim_press(
   _data: *const u8,
   _event: *const c_void,
   phase: u8,
   hitbox: *const c_void,
   window: *const c_void,
   app: *mut u8,
) {
   let _ = std::panic::catch_unwind(|| {
      if phase == PHASE_CAPTURE {
         PRESS_IN_CARD.store(false, Ordering::Relaxed);
         if let Some(bounds) = unsafe { crate::edge_scroll::hitbox_bounds(hitbox.cast()) } {
            *SCRIM_BOUNDS.lock().unwrap_or_else(PoisonError::into_inner) = bounds;
         }
         return;
      }
      let Some(sym) = DISMISS_SYM.get() else {
         return;
      };
      if phase != PHASE_BUBBLE || app.is_null() || !unsafe { (sym.is_hovered)(hitbox, window) } {
         return;
      }
      unsafe { app.add(sym.propagate_event).write(0) };
      if !PRESS_IN_CARD.swap(false, Ordering::Relaxed) {
         close_active();
      }
   });
}

unsafe fn card_press(
   _data: *const u8,
   _event: *const c_void,
   phase: u8,
   hitbox: *const c_void,
   window: *const c_void,
   _app: *mut u8,
) {
   let _ = std::panic::catch_unwind(|| {
      if phase == PHASE_BUBBLE
         && let Some(sym) = DISMISS_SYM.get()
         && unsafe { (sym.is_hovered)(hitbox, window) }
      {
         PRESS_IN_CARD.store(true, Ordering::Relaxed);
      }
   });
}

static SELECT_UNPRESSABLE: AtomicBool = AtomicBool::new(false);

unsafe fn modal_press(
   data: *const u8,
   _event: *const c_void,
   phase: u8,
   hitbox: *const c_void,
   window: *const c_void,
   _app: *mut u8,
) {
   let _ = std::panic::catch_unwind(|| {
      if phase != PHASE_BUBBLE || !hovered(hitbox, window) || active_modal().active.is_none() {
         return;
      }
      if let Some(ModalAction::PageButton(cb)) = lookup_modal_action((data as u64).wrapping_sub(1))
      {
         page_work(move || cb());
      }
   });
}

#[derive(Clone)]
struct ListPress {
   key:      u32,
   on_event: Arc<dyn Fn(PageEvent) + Send + Sync>,
   pressed:  bool,
   menu:     Vec<ChoiceSpec>,
   profile:  Option<Person>,
}

struct RowMenu {
   instance: u64,
   at:       [f32; 2],
   row:      ListPress,
}

static ROW_MENU: Mutex<Option<RowMenu>> = Mutex::new(None);
static SCRIM_BOUNDS: Mutex<[f32; 4]> = Mutex::new([0.0; 4]);

fn row_menu() -> MutexGuard<'static, Option<RowMenu>> {
   ROW_MENU.lock().unwrap_or_else(PoisonError::into_inner)
}

fn close_row_menu() -> bool {
   let open = row_menu().take().is_some();
   if open {
      refresh_overlays();
   }
   open
}

#[cfg(x86_desktop)]
unsafe fn secondary_press_at(event: *const c_void, hitbox: *const c_void) -> Option<[f32; 2]> {
   const POSITION_BEFORE_BUTTON: [usize; 2] = [16, 8];
   if unsafe { mouse_button(event) }? != MouseButton::Right {
      return None;
   }
   let [left, top, width, height] = unsafe { crate::edge_scroll::hitbox_bounds(hitbox.cast()) }?;
   let button = DISMISS_SYM.get()?.button;
   let point = POSITION_BEFORE_BUTTON
      .into_iter()
      .filter_map(|back| button.checked_sub(back))
      .map(|at| unsafe { event.cast::<u8>().add(at).cast::<[f32; 2]>().read_unaligned() })
      .find(|[x, y]| (left..=left + width).contains(x) && (top..=top + height).contains(y));
   Some(point.unwrap_or([left + 24.0, top + height]))
}

#[cfg(not(x86_desktop))]
const unsafe fn secondary_press_at(
   _event: *const c_void,
   _hitbox: *const c_void,
) -> Option<[f32; 2]> {
   None
}

#[cfg(x86_desktop)]
unsafe fn primary_press(event: *const c_void) -> bool {
   matches!(unsafe { mouse_button(event) }, Some(MouseButton::Left))
}

#[cfg(not(x86_desktop))]
const unsafe fn primary_press(_event: *const c_void) -> bool {
   true
}

unsafe fn list_press(
   data: *const u8,
   event: *const c_void,
   phase: u8,
   hitbox: *const c_void,
   window: *const c_void,
   app: *mut u8,
) {
   let _ = std::panic::catch_unwind(|| {
      if phase != PHASE_BUBBLE || !hovered(hitbox, window) {
         return;
      }
      let instance = {
         let state = active_modal();
         if state.active.is_none() {
            return;
         }
         state.instance_id
      };
      let Some(ModalAction::ListItem(row)) = lookup_modal_action((data as u64).wrapping_sub(1))
      else {
         return;
      };
      if let Some([x, y]) = unsafe { secondary_press_at(event, hitbox) } {
         if !row.menu.is_empty() {
            let [left, top, ..] = *SCRIM_BOUNDS.lock().unwrap_or_else(PoisonError::into_inner);
            *row_menu() = Some(RowMenu {
               instance,
               at: [x - left, y - top],
               row,
            });
            refresh_overlays();
         }
      } else if unsafe { primary_press(event) } {
         if let Some(person) = row.profile
            && let Some(bounds) = unsafe { crate::edge_scroll::hitbox_bounds(hitbox.cast()) }
         {
            unsafe { crate::profile_card::open(person, bounds, window.cast_mut(), app.cast()) };
         }
         if row.pressed {
            page_work(move || (row.on_event)(PageEvent::Pressed(row.key)));
         }
      }
   });
}

unsafe fn row_menu_away(
   _data: *const u8,
   _event: *const c_void,
   phase: u8,
   hitbox: *const c_void,
   window: *const c_void,
   app: *mut u8,
) {
   let _ = std::panic::catch_unwind(|| {
      if phase == PHASE_BUBBLE && hovered(hitbox, window) {
         close_row_menu();
         unsafe { stop_propagation(app) };
      }
   });
}

unsafe fn swallow_press(
   _data: *const u8,
   _event: *const c_void,
   phase: u8,
   hitbox: *const c_void,
   window: *const c_void,
   app: *mut u8,
) {
   let _ = std::panic::catch_unwind(|| {
      if phase != PHASE_BUBBLE || app.is_null() {
         return;
      }
      let Some(sym) = DISMISS_SYM.get() else {
         return;
      };
      unsafe {
         if (sym.is_hovered)(hitbox, window) {
            app.add(sym.propagate_event).write(0);
         }
      }
   });
}

pub fn swallow_presses(div: &mut RawDiv) -> bool {
   on_mouse_down(div, &SWALLOW_PRESS_VTBL)
}

fn on_mouse_down(div: &mut RawDiv, vtbl: &'static RcFnVtbl) -> bool {
   listen_mouse_down(div, ptr::dangling_mut::<u8>(), vtbl)
}

pub fn hovered(hitbox: *const c_void, window: *const c_void) -> bool {
   DISMISS_SYM
      .get()
      .is_some_and(|sym| unsafe { (sym.is_hovered)(hitbox, window) })
}

#[cfg(x86_desktop)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
   Left,
   Right,
   Other,
}

#[cfg(x86_desktop)]
pub unsafe fn mouse_button(event: *const c_void) -> Option<MouseButton> {
   let sym = DISMISS_SYM.get()?;
   if event.is_null() {
      return None;
   }
   let raw = unsafe { event.cast::<u8>().add(sym.button).read() };
   Some(match raw {
      2 => MouseButton::Left,
      3 => MouseButton::Right,
      _ => MouseButton::Other,
   })
}

pub unsafe fn stop_propagation(app: *mut u8) -> bool {
   let Some(sym) = DISMISS_SYM.get() else {
      return false;
   };
   if app.is_null() {
      return false;
   }
   unsafe { app.add(sym.propagate_event).write(0) };
   true
}

pub fn interactivity(div: &mut RawDiv) -> Option<*mut u8> {
   let sym = DISMISS_SYM.get()?;
   let boxed = unsafe {
      div.as_mut_ptr()
         .add(sym.interactivity)
         .cast::<*mut u8>()
         .read_unaligned()
   };
   (!boxed.is_null()).then_some(boxed)
}

#[repr(C)]
struct RawVec<T> {
   cap: usize,
   ptr: *mut T,
   len: usize,
}

unsafe fn grow_push<T>(vec: *mut c_void, grow: usize, value: T) {
   let list = vec.cast::<RawVec<T>>();
   unsafe {
      let RawVec { cap, len, .. } = list.read_unaligned();
      if len == cap {
         std::mem::transmute::<usize, GrowFn>(grow)(vec);
      }
      let RawVec { ptr, .. } = list.read_unaligned();
      ptr.add(len).write(value);
      (&raw mut (*list).len).write_unaligned(len + 1);
   }
}

pub unsafe fn push_listener(
   push: VecPush,
   listeners: *mut c_void,
   data: *mut u8,
   vtbl: &'static RcFnVtbl,
) {
   unsafe {
      match push {
         VecPush::Call(push) => {
            std::mem::transmute::<usize, ListenerPushFn>(push)(listeners, data, vtbl);
         },
         VecPush::Grow(grow) => grow_push(listeners, grow, (data, ptr::from_ref(vtbl))),
      }
   }
}

pub fn listen_mouse_down(div: &mut RawDiv, data: *mut u8, vtbl: &'static RcFnVtbl) -> bool {
   let (Some(sym), Some(interactivity)) = (DISMISS_SYM.get(), interactivity(div)) else {
      return false;
   };
   unsafe {
      push_listener(
         sym.push,
         interactivity.add(sym.mouse_down_listeners).cast::<c_void>(),
         data,
         vtbl,
      );
   }
   true
}

unsafe extern "C" fn modal_close_callback(
   _self_ptr: *const u64,
   _window: *mut c_void,
   _cx: *mut c_void,
) {
   let _ = std::panic::catch_unwind(close_active);
}

unsafe fn modal_switch_callback(
   self_ptr: *const u64,
   checked: u8,
   _window: *mut c_void,
   _app: *mut c_void,
) {
   if self_ptr.is_null() {
      return;
   }
   let _ = std::panic::catch_unwind(|| {
      let id = unsafe { *self_ptr };
      if let Some(ModalAction::Switch(on_toggle)) = lookup_modal_action(id) {
         let on = checked != 0;
         page_work(move || on_toggle(on));
      }
   });
}

unsafe fn modal_select_callback(
   self_ptr: *const u64,
   value: *const gpui::SharedString,
   _window: *mut c_void,
   _app: *mut c_void,
) {
   if self_ptr.is_null() || value.is_null() {
      return;
   }
   let _ = std::panic::catch_unwind(|| {
      let (id, value) = unsafe { (*self_ptr, gpui::shared_str(value)) };
      let Some(ModalAction::Select(options)) = lookup_modal_action(id) else {
         return;
      };
      if let Some(pick) = value.and_then(|at| options.get(at.parse::<usize>().ok()?).cloned()) {
         page_work(move || pick());
      }
   });
}

unsafe extern "C" fn modal_button_callback(
   self_ptr: *const u64,
   _event: *const c_void,
   _window: *mut c_void,
   app: *mut c_void,
) {
   if self_ptr.is_null() {
      return;
   }
   let _ = std::panic::catch_unwind(|| {
      if active_modal().active.is_none() {
         return;
      }
      let id = unsafe { *self_ptr };
      if let Some(action) = lookup_modal_action(id) {
         run_action(action, app);
      }
   });
}

#[cfg_attr(
   not(any(x86_desktop, target_os = "macos")),
   expect(dead_code, reason = "only the GPUI key dispatch hook presses Enter")
)]
pub fn submit_on_enter(app: *mut c_void) -> bool {
   let action = match active_modal().active.as_ref() {
      Some(ActiveModal::InstallUrl(inst)) if !matches!(inst.status, FieldStatus::Working(_)) => {
         ModalAction::SubmitInstallUrl
      },
      Some(ActiveModal::Page { spec, .. }) if !spec.sections.iter().any(multiline) => {
         let Some(primary) = spec.sections.iter().find_map(|section| {
            match section {
               ModalSection::Footer(buttons) => buttons.iter().find(|button| button.primary),
               _ => None,
            }
         }) else {
            return false;
         };
         ModalAction::PageButton(Arc::clone(&primary.on_press))
      },
      _ => return false,
   };
   let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_action(action, app)));
   true
}

#[cfg_attr(
   not(any(x86_desktop, target_os = "macos")),
   expect(dead_code, reason = "only the GPUI key dispatch hook presses Enter")
)]
fn multiline(section: &ModalSection) -> bool {
   fn holds(node: &PageNode) -> bool {
      matches!(node.kind, PageKind::Input { multiline: true, .. })
         || node.children.iter().any(holds)
   }
   match section {
      ModalSection::Tree { root, .. } => holds(root),
      _ => false,
   }
}

fn run_action(action: ModalAction, app: *mut c_void) {
   match action {
      ModalAction::Close => close_active(),
      ModalAction::PageButton(cb) => page_work(move || cb()),
      ModalAction::Switch(_) | ModalAction::Select(_) | ModalAction::ListItem(_) => {},
      ModalAction::CopyCode => {
         if let Some(code) = read_field(app, FieldSlot::Code) {
            match phoenix_ui_desktop::copy(&code) {
               Ok(()) => phoenix_ui_desktop::toast("Copied plugin source"),
               Err(err) => {
                  log::warn!("desktop modal: copy: {err}");
                  phoenix_ui_desktop::toast("Couldn't copy that. Try again.");
               },
            }
         }
      },
      ModalAction::SaveCode(plugin) => {
         let Some(code) = read_field(app, FieldSlot::Code) else {
            set_editor_status(FieldStatus::Failed("Could not read text field".to_owned()));
            return;
         };
         save_code(&plugin, &code);
      },
      ModalAction::TogglePreview => toggle_preview(app),
      ModalAction::SubmitInstallUrl => {
         let target = match active_modal().active.as_ref() {
            Some(ActiveModal::InstallUrl(inst)) => inst.target.clone(),
            _ => return,
         };
         match target {
            FieldTarget::Install => {},
            FieldTarget::Setting(field) => {
               save_setting(app, &field);
               return;
            },
            FieldTarget::Prompt(prompt) => {
               let Some(raw) = read_field(app, FieldSlot::Url) else {
                  set_install_status(FieldStatus::Failed(
                     "Could not read the text field".to_owned(),
                  ));
                  return;
               };
               let text = raw.trim().to_owned();
               if text.is_empty() {
                  return;
               }
               close_active();
               std::thread::spawn(move || (prompt.on_submit)(text));
               return;
            },
         }
         let Some(raw) = read_field(app, FieldSlot::Url) else {
            set_install_status(FieldStatus::Failed("Could not read URL field".to_owned()));
            return;
         };
         let url = raw.trim().to_owned();
         if url.is_empty() {
            set_install_status(FieldStatus::Failed(
               "Enter an https:// link to a plugin .js file".to_owned(),
            ));
            return;
         }
         set_install_status(FieldStatus::Working(
            "Downloading and installing plugin...".to_owned(),
         ));
         std::thread::spawn(move || {
            match phoenix_runtime::install(&url) {
               Ok(installed) => {
                  close_install_url();
                  phoenix_ui_desktop::toast(&installed.to_string());
               },
               Err(phoenix_runtime::Error::Declined { .. }) => close_install_url(),
               Err(err) => {
                  set_install_status(FieldStatus::Failed(err.to_string()));
               },
            }
         });
      },
   }
}

pub static DIV_ID: AtomicUsize = AtomicUsize::new(0);

pub fn open_page(spec: PageModalSpec) -> u64 {
   open_page_closing(spec, None)
}

type OnClose = Arc<dyn Fn() + Send + Sync>;

static ON_CLOSE: Mutex<Option<(u64, OnClose)>> = Mutex::new(None);

pub fn open_page_closing(spec: PageModalSpec, on_close: Option<OnClose>) -> u64 {
   resolve_pending_choice();
   let id = NEXT_PAGE_ID.fetch_add(1, Ordering::Relaxed);
   *ON_CLOSE.lock().unwrap_or_else(PoisonError::into_inner) = on_close.map(|run| (id, run));
   set_active(ActiveModal::Page { id, spec });
   id
}

fn take_on_close(id: u64) -> Option<OnClose> {
   let mut slot = ON_CLOSE.lock().unwrap_or_else(PoisonError::into_inner);
   if slot.as_ref().is_some_and(|(page, _)| *page == id) {
      slot.take().map(|(_, run)| run)
   } else {
      None
   }
}

pub fn hooked() -> bool {
   ORIG_OVERLAY_RENDER.get().is_some()
}

pub fn has_entities() -> bool {
   FIELD_SYM.get().is_some()
}

static WINDOW_SEEN: AtomicBool = AtomicBool::new(false);
static MODAL_RENDERED: AtomicBool = AtomicBool::new(false);
static FRAMES: AtomicU64 = AtomicU64::new(0);

pub fn frames() -> u64 {
   FRAMES.load(Ordering::Acquire)
}

pub fn window_seen() -> bool {
   WINDOW_SEEN.load(Ordering::Acquire)
}

pub fn rendered() -> bool {
   MODAL_RENDERED.load(Ordering::Acquire)
}

fn set_active(modal: ActiveModal) {
   let mut guard = active_modal();
   guard.open(modal, Instant::now());
   drop(guard);
   refresh_overlays();
}

pub fn open_choice(
   title: String,
   body: Option<ModalSection>,
   options: Vec<ChoiceOption>,
) -> Arc<Choice> {
   let choice = Arc::new(Choice::new());
   if ORIG_OVERLAY_RENDER.get().is_none() {
      choice.pick(-1);
      return choice;
   }
   resolve_pending_choice();
   let under = match active_modal().active.as_ref() {
      Some(ActiveModal::Page { id, spec }) => Some((*id, spec.clone())),
      Some(
         ActiveModal::Choice { under, .. }
         | ActiveModal::InstallUrl(InstallUrlModal { under, .. })
         | ActiveModal::CodeEditor(CodeEditorModal { under, .. }),
      ) => under.clone(),
      _ => None,
   };

   let mut sections = Vec::with_capacity(2);
   if let Some(body) = body {
      sections.push(body);
   }
   if !options.is_empty() {
      let buttons = options
         .into_iter()
         .enumerate()
         .map(|(index, option)| {
            let picked = Arc::clone(&choice);
            ModalButton {
               label:    option.label,
               danger:   option.danger,
               primary:  false,
               on_press: Arc::new(move || {
                  finish_choice(&picked, i32::try_from(index).unwrap_or(-1));
               }),
            }
         })
         .collect();
      sections.push(ModalSection::Buttons {
         title: None,
         buttons,
      });
   }
   set_active(ActiveModal::Choice {
      spec: PageModalSpec { title, sections },
      choice: Arc::clone(&choice),
      under,
   });
   choice
}

pub fn ask(
   title: String,
   body: Option<ModalSection>,
   options: Vec<ChoiceOption>,
   timeout: Duration,
) -> i32 {
   let choice = open_choice(title, body, options);
   choice.wait(timeout).unwrap_or_else(|| {
      dismiss_choice(&choice);
      -1
   })
}

pub fn dismiss_choice(choice: &Arc<Choice>) {
   finish_choice(choice, -1);
}

fn finish_choice(choice: &Arc<Choice>, index: i32) {
   let mut guard = active_modal();
   let current = matches!(guard.active.as_ref(), Some(ActiveModal::Choice { choice: active, .. }) if Arc::ptr_eq(active, choice));
   choice.pick(index);
   if current {
      guard.close(Instant::now());
   }
   drop(guard);
   if current {
      refresh_overlays();
   }
}

fn resolve_pending_choice() {
   let guard = active_modal();
   if let Some(ActiveModal::Choice { choice, .. }) = guard.active.as_ref() {
      choice.pick(-1);
   }
}

fn uncover(closing: &ActiveModal) -> Option<ActiveModal> {
   match closing {
      ActiveModal::Choice {
         under: Some((id, spec)),
         ..
      }
      | ActiveModal::InstallUrl(InstallUrlModal {
         under: Some((id, spec)),
         ..
      })
      | ActiveModal::CodeEditor(CodeEditorModal {
         under: Some((id, spec)),
         ..
      }) => {
         Some(ActiveModal::Page {
            id:   *id,
            spec: spec.clone(),
         })
      },
      _ => None,
   }
}

pub fn replace_page(id: u64, spec: PageModalSpec) -> bool {
   let mut guard = active_modal();
   let slot = match guard.active.as_mut() {
      Some(
         ActiveModal::Page { id: cur, spec }
         | ActiveModal::Choice {
            under: Some((cur, spec)),
            ..
         },
      ) if *cur == id => spec,
      _ => return false,
   };
   *slot = spec;
   drop(guard);
   refresh_overlays();
   true
}

pub fn close_page(id: u64) {
   let mut guard = active_modal();
   if matches!(&guard.active, Some(ActiveModal::Page { id: cur, .. }) if *cur == id)
      && guard.close(Instant::now())
   {
      drop(guard);
      refresh_overlays();
   }
}

pub fn open_code_editor(plugin: String, initial_source: String) {
   resolve_pending_choice();
   let under = page_shown();
   set_active(ActiveModal::CodeEditor(CodeEditorModal {
      plugin,
      pending_init: Some(initial_source),
      status: FieldStatus::Idle,
      excerpt: None,
      preview: None,
      under,
   }));
}

pub fn open_install_url() {
   resolve_pending_choice();
   set_active(ActiveModal::InstallUrl(InstallUrlModal {
      target:       FieldTarget::Install,
      pending_init: Some(String::new()),
      status:       FieldStatus::Idle,
      under:        None,
   }));
}

pub fn open_setting_editor(field: SettingField) {
   resolve_pending_choice();
   let under = page_shown();
   set_active(ActiveModal::InstallUrl(InstallUrlModal {
      pending_init: Some(String::new()),
      target: FieldTarget::Setting(field),
      status: FieldStatus::Idle,
      under,
   }));
}

fn page_shown() -> Option<(u64, PageModalSpec)> {
   match active_modal().active.as_ref() {
      Some(ActiveModal::Page { id, spec }) => Some((*id, spec.clone())),
      _ => None,
   }
}

pub fn open_prompt(prompt: Prompt) {
   resolve_pending_choice();
   set_active(ActiveModal::InstallUrl(InstallUrlModal {
      target:       FieldTarget::Prompt(prompt),
      pending_init: Some(String::new()),
      status:       FieldStatus::Idle,
      under:        None,
   }));
}

fn save_setting(app: *mut c_void, field: &SettingField) {
   let Some(raw) = read_field(app, FieldSlot::Url) else {
      set_install_status(FieldStatus::Failed(
         "Could not read the text field".to_owned(),
      ));
      return;
   };
   phoenix_runtime::set_setting(
      &field.plugin,
      &field.key,
      phoenix_runtime::Chosen::Text(raw.trim().to_owned()),
   );
   close_active();
   if let Some(then) = field.then.clone() {
      page_work(move || then());
   }
}

fn close_active() {
   resolve_pending_choice();
   let mut guard = active_modal();
   if let Some(ActiveModal::Page { id, .. }) = guard.active.as_ref()
      && let Some(on_close) = take_on_close(*id)
   {
      std::thread::spawn(move || on_close());
   }
   let changed = guard.close(Instant::now());
   drop(guard);
   if changed {
      refresh_overlays();
   }
}

fn set_editor_status(status: FieldStatus) {
   set_editor_failure(status, None);
}

fn set_editor_failure(status: FieldStatus, excerpt: Option<Excerpt>) {
   let mut guard = active_modal();
   if let Some(ActiveModal::CodeEditor(ed)) = guard.active.as_mut() {
      ed.status = status;
      ed.excerpt = excerpt;
   }
   drop(guard);
   refresh_overlays();
}

fn toggle_preview(app: *mut c_void) {
   let previewing = matches!(
      active_modal().active.as_ref(),
      Some(ActiveModal::CodeEditor(ed)) if ed.preview.is_some()
   );
   let preview = if previewing {
      None
   } else {
      let Some(code) = read_field(app, FieldSlot::Code) else {
         set_editor_status(FieldStatus::Failed("Could not read text field".to_owned()));
         return;
      };
      Some(Arc::new(CodeLines::of(&code)))
   };
   let mut guard = active_modal();
   if let Some(ActiveModal::CodeEditor(ed)) = guard.active.as_mut() {
      ed.preview = preview;
   }
   drop(guard);
   refresh_overlays();
}

fn save_code(plugin: &str, code: &str) {
   let saved = phoenix_runtime::installer::check(plugin, code)
      .and_then(|()| phoenix_runtime::save_source(plugin, code.to_owned()));
   let err = match saved {
      Ok(()) => {
         close_active();
         phoenix_ui_desktop::toast(&format!("Saved & reloaded {plugin}"));
         return;
      },
      Err(err) => err,
   };
   let (message, excerpt) = match err {
      phoenix_runtime::Error::PluginSyntax { error, .. } => {
         (format!("Not saved: {error}"), Excerpt::of(code, error.at))
      },
      phoenix_runtime::Error::PluginStart { error, .. } => {
         (
            format!("Not saved, it failed to start: {error}"),
            Excerpt::of(code, error.at),
         )
      },
      other => (format!("Save failed: {other}"), None),
   };
   set_editor_failure(FieldStatus::Failed(message), excerpt);
}

fn close_install_url() {
   let open = matches!(active_modal().active.as_ref(), Some(ActiveModal::InstallUrl(_)));
   if open {
      close_active();
   }
}

fn set_install_status(status: FieldStatus) {
   let mut guard = active_modal();
   if let Some(ActiveModal::InstallUrl(inst)) = guard.active.as_mut() {
      inst.status = status;
   }
   drop(guard);
   refresh_overlays();
}

pub fn refresh_overlays() {
   #[cfg(any(x86_desktop, target_os = "macos"))]
   crate::redraw::invalidate_or_fallback(&[crate::redraw::Target::Overlays]);
   #[cfg(not(any(x86_desktop, target_os = "macos")))]
   force_redraw();
}

pub fn force_redraw() {
   Os::force_redraw(WINDOW_VAL_OFFSET.load(Ordering::Acquire));
}

#[cfg(windows)]
pub fn install_redraw(ix: &crate::located::LazyIndex<'_>) {
   match crate::located::get("gpui::window_validation", || {
      phoenix_sigs::locate::gpui::window_validation(ix)
   }) {
      Ok(found) => {
         crate::os::FORCE_UPDATE_MESSAGE.store(found.message, Ordering::Release);
         WINDOW_VAL_OFFSET.store(found.offset, Ordering::Release);
         log::info!(
            "desktop redraw: window validation +{:#x}, message {:#x}",
            found.offset,
            found.message
         );
      },
      Err(err) => log::warn!("desktop redraw: {err}, forced redraws do nothing"),
   }
}

fn install_hitbox_block(ix: &LazyIndex<'_>, interactivity_size: usize) {
   match crate::located::HITBOX_BEHAVIOR.get(ix) {
      Ok(found) if found.offset > 0 && found.offset < interactivity_size => {
         HITBOX_BEHAVIOR.store(found.offset, Ordering::Release);
         log::info!(
            "desktop modal: dialogs block the mouse (+{:#x})",
            found.offset
         );
      },
      Ok(found) => {
         log::warn!(
            "desktop modal: hitbox behavior +{:#x} lies outside Interactivity, dialogs let the \
             mouse through",
            found.offset
         );
      },
      Err(err) => {
         log::warn!("desktop modal: {err}, dialogs let hover, scroll and release through");
      },
   }
}

pub(crate) fn block_mouse(div: &mut RawDiv) -> bool {
   let offset = HITBOX_BEHAVIOR.load(Ordering::Acquire);
   if offset == 0 {
      return false;
   }
   let Some(interactivity) = interactivity(div) else {
      return false;
   };
   unsafe { interactivity.add(offset).write(BLOCK_MOUSE) };
   true
}

fn set_dismiss(found: &Dismiss, interactivity: usize) {
   let _ = DISMISS_SYM.set(unsafe {
      DismissSymbols {
         push: found.listener_push,
         is_hovered: std::mem::transmute::<usize, IsHoveredFn>(found.hitbox_is_hovered),
         interactivity,
         mouse_down_listeners: found.mouse_down_listeners,
         propagate_event: found.propagate_event,
         #[cfg(x86_desktop)]
         button: found.button,
      }
   });
}

#[cfg(arm64_desktop)]
fn install_mouse_down_fallback(ix: &LazyIndex<'_>, div: &DivLayout) {
   match crate::located::get("modal::dismiss", || modal::dismiss(ix, div)) {
      Ok(found) => {
         set_dismiss(&found, div.interactivity);
         log::info!("desktop mouse_down: resolved {found:x?}");
      },
      Err(err) => log::warn!("desktop mouse_down: {err}, rowDoubleTap disabled"),
   }
}

#[expect(clippy::too_many_lines, reason = "one symbol table per located group")]
pub fn install(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let (Some(_), Some(gpui_layout)) = (gpui::div_into_any_addr(), gpui::layout()) else {
      log::warn!("desktop modal: GPUI builders unavailable, skipping");
      return;
   };
   if !gpui::supports_push_any() {
      log::warn!("desktop modal: Div::child(AnyElement) unavailable, skipping");
      return;
   }
   let located = crate::located::MODAL.get(ix);
   let found = match located {
      Ok(m) => m,
      Err(err) => {
         log::warn!("desktop modal: {err}, native modals disabled");
         #[cfg(arm64_desktop)]
         install_mouse_down_fallback(ix, &gpui_layout.div);
         return;
      },
   };
   set_dismiss(&found.dismiss, gpui_layout.div.interactivity);
   install_hitbox_block(ix, gpui_layout.div.interactivity_size);
   if let Ok(found) = crate::located::HITBOX_BEHAVIOR.get(ix) {
      crate::picker::install(image, found.insert_hitbox);
   }

   let modal_sym = match (|| -> Result<ModalSymbols, &'static str> {
      let modal_new = sret_wrap(found.modal_new)?;
      let modal_into_any = sret_wrap(found.modal_into_any)?;
      let modal_child_div = sret_wrap(found.modal_child_div)?;
      let modal_footer_button = sret_wrap(found.modal_footer_button)?;
      DIV_ID.store(found.div_id, Ordering::Release);
      let div_id = sret_wrap(found.div_id)?;
      Ok(unsafe {
         ModalSymbols {
            vec_push_any:        found.vec_push_any,
            modal_new:           std::mem::transmute::<usize, ModalNewFn>(modal_new),
            modal_into_any:      std::mem::transmute::<usize, ModalIntoAnyFn>(modal_into_any),
            modal_child_div:     std::mem::transmute::<usize, ModalChildDivFn>(modal_child_div),
            modal_footer_button: std::mem::transmute::<usize, ModalFooterBtnFn>(
               modal_footer_button,
            ),
            div_id:              std::mem::transmute::<usize, DivIdFn>(div_id),
            layout:              found.layout,
         }
      })
   })() {
      Ok(sym) => sym,
      Err(err) => {
         log::warn!("desktop modal: {err}, native modals disabled");
         return;
      },
   };
   let _ = MODAL_SYM.set(modal_sym);
   install_deferred(ix);

   match crate::located::TEXT_FIELDS.get(ix) {
      Ok(tf) => {
         let wrapped = (|| -> Result<TextFieldSymbols, &'static str> {
            let cx_new_single = sret_wrap(tf.cx_new_single)?;
            let cx_new_multiline = sret_wrap(tf.cx_new_multiline)?;
            let text_get = sret_wrap(tf.text_get)?;
            let entity_downgrade = sret_wrap(tf.entity_downgrade)?;
            let text_input_new = sret_wrap(tf.text_input_new)?;
            let text_input_into_any = sret_wrap(tf.text_input_into_any)?;
            let text_area_new = sret_wrap(tf.text_area_new)?;
            let text_area_into_any = sret_wrap(tf.text_area_into_any)?;
            Ok(unsafe {
               TextFieldSymbols {
                  cx_new_single:       std::mem::transmute::<usize, CxNewFieldFn>(cx_new_single),
                  cx_new_multiline:    std::mem::transmute::<usize, CxNewFieldFn>(cx_new_multiline),
                  entity_map_get:      std::mem::transmute::<usize, EntityMapGetFn>(
                     tf.entity_map_get,
                  ),
                  text_get:            std::mem::transmute::<usize, TextGetFn>(text_get),
                  arc_drop_slow:       std::mem::transmute::<usize, ArcDropSlowFn>(
                     tf.arc_drop_slow,
                  ),
                  set_value:           match tf.set_value_arg {
                     ValueArg::Borrowed => {
                        SetValue::Borrowed(std::mem::transmute::<usize, SetValueFn>(tf.set_value))
                     },
                     ValueArg::Windowless => {
                        SetValue::Windowless(std::mem::transmute::<usize, SetValueWindowlessFn>(
                           tf.set_value,
                        ))
                     },
                     ValueArg::Promoted => {
                        SetValue::Promoted(std::mem::transmute::<usize, SetValuePromotedFn>(
                           tf.set_value,
                        ))
                     },
                  },
                  update_entity_dyn:   std::mem::transmute::<usize, UpdateEntityDynFn>(
                     tf.update_entity_dyn,
                  ),
                  entity_downgrade:    std::mem::transmute::<usize, EntityDowngradeFn>(
                     entity_downgrade,
                  ),
                  weak_drop:           std::mem::transmute::<usize, WeakDropFn>(tf.weak_drop),
                  text_input_new:      std::mem::transmute::<usize, TextInputNewFn>(text_input_new),
                  text_input_into_any: std::mem::transmute::<usize, TextInputIntoAnyFn>(
                     text_input_into_any,
                  ),
                  text_area_new:       std::mem::transmute::<usize, TextAreaNewFn>(text_area_new),
                  text_area_into_any:  std::mem::transmute::<usize, TextAreaIntoAnyFn>(
                     text_area_into_any,
                  ),
                  layout:              tf.layout,
               }
            })
         })();
         match wrapped {
            Ok(sym) => {
               let _ = FIELD_SYM.set(sym);
               log::info!(
                  "desktop modal: resolved native TextInput/TextArea (single={:#x}, multi={:#x}) \
                   {:x?}",
                  tf.cx_new_single,
                  tf.cx_new_multiline,
                  tf.layout,
               );
            },
            Err(err) => {
               log::warn!("desktop modal: native TextInput/TextArea thunk failed: {err}");
            },
         }
      },
      Err(err) => {
         log::warn!("desktop modal: native TextInput/TextArea unavailable: {err}");
      },
   }

   let args = found.overlay_args;
   if !crate::X86_CODE && args > 8 {
      log::warn!("desktop modal: Workspace::render_overlays takes {args} arguments, skipping");
      return;
   }
   OVERLAY_ARGS.store(args, Ordering::Release);
   if let Some(scope) = found.overlay_scope {
      let _ = OVERLAY_SCOPE.set(scope);
   }
   let Some(orig) = (unsafe {
      crate::hook_sret::<OverlayRenderFn>(
         image,
         found.overlay_render,
         overlay_render_detour as *const () as usize,
         "desktop modal: overlay render hook failed",
      )
   }) else {
      return;
   };
   let _ = ORIG_OVERLAY_RENDER.set(orig);
   install_settings_layer(image, ix);
   install_transitions(ix);
   crate::notices::enable(ANIMATION_FRAME.get().is_some());
   log::info!(
      "desktop modal: hooked Workspace::render_overlays @ {:#x} (push={:x?}) {:x?}",
      found.overlay_render,
      found.vec_push_any,
      found.layout,
   );
}

fn install_deferred(ix: &LazyIndex<'_>) {
   let found = crate::located::DEFERRED
      .get(ix)
      .and_then(|found| Ok((sret_wrap(found.into_any)?, found.priority)));
   match found {
      Ok((into_any, priority)) => {
         let _ = DEFERRED_SYM.set(DeferredSymbols {
            into_any: unsafe { std::mem::transmute::<usize, DeferredIntoAnyFn>(into_any) },
            priority,
         });
      },
      Err(err) => log::warn!("desktop modal: {err}, raised parts of a page cover Velacord windows"),
   }
}

fn install_settings_layer(image: &Image<'static>, ix: &LazyIndex<'_>) {
   let located = crate::located::get("settings::settings_layer", || settings::settings_layer(ix));
   let func = match located {
      Ok(func) => func,
      Err(err) => {
         log::warn!("desktop modal: {err}, modals stay under Settings");
         return;
      },
   };
   if let Some(orig) = unsafe {
      crate::hook_sret::<SettingsLayerFn>(
         image,
         func,
         settings_layer_detour as *const () as usize,
         "desktop modal: Settings layer hook failed",
      )
   } {
      let _ = ORIG_SETTINGS_LAYER.set(orig);
      log::info!("desktop modal: hooked Settings layer @ {func:#x}");
   }
}

fn install_transitions(ix: &LazyIndex<'_>) {
   let anim = crate::located::ANIMATION_FRAME.get(ix);
   match anim {
      Ok(addr) => {
         let _ = ANIMATION_FRAME.set(unsafe {
            std::mem::transmute::<usize, AnimationFrameFn>(addr)
         });
         log::info!("desktop modal: resolved animation_frame @ {addr:#x}");
      },
      Err(err) => log::info!("desktop modal: animation_frame unavailable ({err}), using timer"),
   }

   if !crate::X86_CODE {
      match crate::located::SCALE_FADE.get(ix) {
         Ok(sf) => {
            match sret_wrap(sf.into_any) {
               Ok(into_any) => {
                  let _ = SCALE_FADE.set(unsafe {
                     ScaleFadeSymbols {
                        into_any:   std::mem::transmute::<usize, ScaleFadeIntoAnyFn>(into_any),
                        caller_loc: sf
                           .caller_loc
                           .map_or(std::ptr::null(), |loc| loc as *const c_void),
                        layout:     sf.layout,
                     }
                  });
                  log::info!(
                     "desktop modal: resolved ScaleFade @ {:#x} {:x?}",
                     sf.into_any,
                     sf.layout,
                  );
               },
               Err(err) => log::warn!("desktop modal: ScaleFade thunk failed: {err}"),
            }
         },
         Err(err) => log::info!("desktop modal: ScaleFade unavailable ({err}), fading opacity"),
      }
   }
}

unsafe fn ensure_field_entity(
   app: *mut c_void,
   window: *mut c_void,
   which: FieldSlot,
   placeholder: &'static str,
) -> Option<RawEntity> {
   let multiline = which == FieldSlot::Code;
   let mut guard = FIELD_ENTITIES
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
   let slot = guard.slot(which);
   if let Some(ent) = *slot {
      return Some(ent);
   }
   let ent = unsafe { new_field_entity(app, window, multiline, placeholder) }?;
   *slot = Some(ent);
   drop(guard);
   Some(ent)
}

unsafe fn field_ptr(app: *mut c_void, entity: &RawEntity) -> *mut c_void {
   let Some(tf) = FIELD_SYM.get() else {
      return ptr::null_mut();
   };
   if app.is_null() {
      return ptr::null_mut();
   }
   unsafe {
      (tf.entity_map_get)(
         app.cast::<u8>()
            .add(tf.layout.app_entities)
            .cast::<c_void>(),
         entity.id_lo,
         entity.id_hi,
      )
   }
}

unsafe fn field_has_pending(tf: &TextFieldSymbols, field: *mut c_void) -> bool {
   if field.is_null() || field as usize == 1 {
      return false;
   }
   let tag = unsafe {
      field
         .cast::<u8>()
         .add(tf.layout.pending_value)
         .read_unaligned()
   };
   tag != 0xff
}

#[repr(C)]
struct SetValueEnv {
   entity: *const RawEntity,
   value:  *const RawString,
   window: *mut c_void,
   tf:     *const TextFieldSymbols,
}

static SET_VALUE_VTBL: RcFnVtbl = RcFnVtbl::sized(
   set_value_trampoline as *const c_void,
   size_of::<SetValueEnv>(),
   align_of::<SetValueEnv>(),
);

unsafe extern "C" fn set_value_trampoline(
   env: *mut SetValueEnv,
   field: *mut c_void,
   _any_vtbl: *const c_void,
   app: *mut c_void,
) {
   if env.is_null() || field.is_null() || app.is_null() {
      return;
   }
   let _ = std::panic::catch_unwind(|| {
      unsafe {
         let env = &*env;
         let tf = &*env.tf;
         let mut ctx = MaybeUninit::<RawContext>::uninit();
         let ctx_ptr = ctx.as_mut_ptr();
         (*ctx_ptr).app = app;
         (tf.entity_downgrade)(&raw mut (*ctx_ptr).weak, env.entity);
         let mut ctx = ctx.assume_init();
         match tf.set_value {
            SetValue::Borrowed(set_value) => {
               set_value(field, env.value, env.window, &raw mut ctx);
            },
            SetValue::Windowless(set_value) => set_value(field, env.value, &raw mut ctx),
            SetValue::Promoted(set_value) => {
               let value = &*env.value;
               set_value(field, value.ptr, value.len, env.window, &raw mut ctx);
            },
         }
         (tf.weak_drop)(
            (&raw mut ctx.weak)
               .cast::<u8>()
               .add(tf.layout.weak_ptr)
               .cast::<c_void>(),
         );
      }
   });
}

unsafe fn set_field_text(app: *mut c_void, window: *mut c_void, entity: &RawEntity, text: &str) {
   const NAME: &str = "FieldState";
   let Some(tf) = FIELD_SYM.get() else {
      return;
   };
   if app.is_null() || window.is_null() {
      return;
   }
   let value = RawString {
      cap: text.len(),
      ptr: text.as_ptr(),
      len: text.len(),
   };
   let mut env = SetValueEnv {
      entity: ptr::from_ref(entity),
      value: &raw const value,
      window,
      tf: ptr::from_ref(tf),
   };
   unsafe {
      (tf.update_entity_dyn)(
         app,
         ptr::from_ref(entity),
         NAME.as_ptr(),
         NAME.len(),
         (&raw mut env).cast::<c_void>(),
         &raw const SET_VALUE_VTBL,
      );
   }
}

#[expect(
   clippy::needless_pass_by_value,
   reason = "consuming `ss` prevents use after its heap payload is released"
)]
unsafe fn release_shared_string(tf: &TextFieldSymbols, ss: SharedString) {
   if ss.tag != SharedString::ARC || ss.ptr.is_null() {
      return;
   }
   if !(ss.ptr as usize).is_multiple_of(std::mem::align_of::<AtomicUsize>()) {
      log::warn!("desktop modal: misaligned Arc header, skipping release");
      return;
   }
   #[expect(clippy::cast_ptr_alignment, reason = "an `Arc` header is word aligned")]
   let strong = unsafe { &*ss.ptr.cast::<AtomicUsize>() };
   if strong.fetch_sub(1, Ordering::Release) == 1 {
      std::sync::atomic::fence(Ordering::Acquire);
      let mut arc = RawArcStr {
         ptr: ss.ptr,
         len: ss.len,
      };
      unsafe { (tf.arc_drop_slow)(&raw mut arc) };
   }
}

unsafe fn new_field_entity(
   app: *mut c_void,
   window: *mut c_void,
   multiline: bool,
   placeholder: &'static str,
) -> Option<RawEntity> {
   let tf = FIELD_SYM.get()?;
   if app.is_null() || window.is_null() {
      return None;
   }
   let ent = unsafe {
      let mut out = MaybeUninit::<RawEntity>::uninit();
      if multiline {
         (tf.cx_new_multiline)(out.as_mut_ptr(), app, window);
      } else {
         (tf.cx_new_single)(out.as_mut_ptr(), app, window);
      }
      let ent = out.assume_init();
      let field = field_ptr(app, &ent);
      if !field.is_null()
         && field as usize != 1
         && let Placeholders::Field(slots) = tf.layout.placeholders
      {
         for slot in slots {
            field
               .cast::<u8>()
               .add(slot)
               .cast::<SharedString>()
               .write_unaligned(SharedString::from_static(placeholder));
         }
      }
      ent
   };
   Some(ent)
}

unsafe fn read_field_text(app: *mut c_void, entity: &RawEntity) -> Option<String> {
   let tf = FIELD_SYM.get()?;
   let field = unsafe { field_ptr(app, entity) };
   if field.is_null() || field as usize == 1 {
      return None;
   }
   let mut ss = MaybeUninit::<SharedString>::uninit();
   unsafe { (tf.text_get)(ss.as_mut_ptr(), field, app) };
   let ss = unsafe { ss.assume_init() };

   let result = unsafe { decode_shared_string(&ss) };

   unsafe { release_shared_string(tf, ss) };

   Some(result)
}

unsafe fn decode_shared_string(ss: &SharedString) -> String {
   let tag = ss.tag;
   if tag < SharedString::STATIC {
      let bytes =
         unsafe { slice::from_raw_parts(ptr::from_ref(ss).cast::<u8>().add(1), usize::from(tag)) };
      return String::from_utf8_lossy(bytes).into_owned();
   }
   if tag == SharedString::STATIC {
      if ss.ptr.is_null() || ss.len == 0 {
         return String::new();
      }
      let bytes = unsafe { slice::from_raw_parts(ss.ptr, ss.len) };
      return String::from_utf8_lossy(bytes).into_owned();
   }
   if tag == SharedString::ARC {
      if ss.ptr.is_null() || ss.len == 0 {
         return String::new();
      }
      let bytes = unsafe { slice::from_raw_parts(ss.ptr.add(0x10), ss.len) };
      return String::from_utf8_lossy(bytes).into_owned();
   }
   String::new()
}

fn read_field(app: *mut c_void, which: FieldSlot) -> Option<String> {
   let ent = FIELD_ENTITIES
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .slot(which)
      .as_ref()
      .copied()?;
   unsafe { read_field_text(app, &ent) }
}

unsafe extern "C" fn overlay_render_detour(
   sret: *mut RawVecAny,
   a1: usize,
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
) -> *mut RawVecAny {
   let all = [sret as usize, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11];
   if let Some(scope) = OVERLAY_SCOPE.get()
      && all.get(scope.arg).is_some_and(|arg| arg.to_le_bytes()[0] != scope.value)
      && let Some(orig) = ORIG_OVERLAY_RENDER.get().copied()
   {
      return unsafe { orig(sret, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11) };
   }
   let args = OVERLAY_ARGS.load(Ordering::Acquire);
   let window = ptr::with_exposed_provenance_mut::<c_void>(all[args - 2]);
   let cx = ptr::with_exposed_provenance_mut::<c_void>(all[args - 1]);
   let app = if cx.is_null() {
      ptr::null_mut()
   } else {
      let app = unsafe { *(cx.cast::<*mut c_void>()) };
      unsafe { crate::mana_theme::flush_pending(app) };
      unsafe { crate::stream::renew(app) };
      #[cfg(any(x86_desktop, target_os = "macos"))]
      unsafe { crate::redraw::observe_app(app) };
      unsafe { crate::profile_card::remember(cx) };
      app
   };
   #[cfg(any(x86_desktop, target_os = "macos"))]
   unsafe { crate::redraw::capture(crate::redraw::Target::Overlays, window) };
   let Some(orig) = ORIG_OVERLAY_RENDER.get().copied() else {
      return sret;
   };
   let out = unsafe { orig(sret, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11) };
   WINDOW_SEEN.store(true, Ordering::Release);
   FRAMES.fetch_add(1, Ordering::AcqRel);
   if !holds_vec(sret) {
      if !NOT_A_VEC.swap(true, Ordering::AcqRel) {
         log::warn!(
            "desktop modal: render_overlays returned no Vec<AnyElement>, skipping modals and \
             banners on such frames"
         );
      }
      return out;
   }
   gpui::with_app(app, || {
      push_modal(sret, window, cx);
      crate::picker::begin_frame();
      if !sret.is_null()
         && let Some(layer) = crate::picker::overlay(window, app)
      {
         push_overlay(sret, layer);
      }
      #[cfg(x86_desktop)]
      if !sret.is_null()
         && let Ok(Some(layer)) = std::panic::catch_unwind(|| crate::image_zoom::overlay(window, app))
      {
         push_overlay(sret, layer);
      }
      if !sret.is_null() {
         let _ = std::panic::catch_unwind(|| {
            if let Some(notices) = unsafe { crate::notices::build(window, app) } {
               push_overlay(sret, notices);
            }
         });
         if let Ok(Some(layer)) = std::panic::catch_unwind(|| crate::layout_edit::overlay(window, app)) {
            push_overlay(sret, layer);
         }
      }
   });
   out
}

static NOT_A_VEC: AtomicBool = AtomicBool::new(false);

const fn holds_vec(sret: *const RawVecAny) -> bool {
   if sret.is_null() {
      return false;
   }
   let vec = unsafe { ptr::read(sret) };
   vec.len <= vec.cap && vec.cap <= 1 << 16 && (vec.cap == 0 || !vec.ptr.is_null())
}

fn raised(child: RawAnyElement) -> RawAnyElement {
   let (Some(deferred), Some(caller)) = (DEFERRED_SYM.get(), gpui::caller_loc()) else {
      return child;
   };
   let mut raw = RawDeferred::zeroed();
   raw.put(0, child);
   raw.put(deferred.priority, ABOVE_PAGE);
   let mut out = MaybeUninit::<RawAnyElement>::uninit();
   unsafe {
      (deferred.into_any)(out.as_mut_ptr(), &raw mut raw, caller);
      out.assume_init()
   }
}

fn push_overlay(sret: *mut RawVecAny, div: RawDiv) {
   let Some(msym) = MODAL_SYM.get() else {
      return;
   };
   let mut any = MaybeUninit::<RawAnyElement>::uninit();
   gpui::write_any(div, any.as_mut_ptr());
   unsafe {
      let mut any = raised(any.assume_init());
      match msym.vec_push_any {
         VecPush::Call(push) => {
            std::mem::transmute::<usize, VecPushAnyFn>(push)(sret, &raw mut any);
         },
         VecPush::Grow(grow) => grow_push(sret.cast::<c_void>(), grow, any),
      }
   }
}

pub fn settings_drawn_after(ms: u64) -> bool {
   SETTINGS_AT.load(Ordering::Acquire) > ms
}

fn settings_drawn_recently() -> bool {
   let at = SETTINGS_AT.load(Ordering::Acquire);
   if at == 0 || gpui::now_ms().saturating_sub(at) >= SETTINGS_RECENT_MS {
      return false;
   }
   if !RECHECK.swap(true, Ordering::AcqRel) {
      std::thread::spawn(|| {
         std::thread::sleep(std::time::Duration::from_millis(SETTINGS_RECENT_MS + 100));
         RECHECK.store(false, Ordering::Release);
         refresh_overlays();
      });
   }
   true
}

fn push_modal(sret: *mut RawVecAny, window: *mut c_void, cx: *mut c_void) {
   if !MODAL_OPEN.load(Ordering::Acquire) {
      IN_SETTINGS.store(false, Ordering::Release);
      return;
   }
   if IN_SETTINGS.load(Ordering::Acquire) || sret.is_null() || cx.is_null() {
      return;
   }
   if settings_drawn_recently() {
      return;
   }

   let _ = std::panic::catch_unwind(|| {
      let app = unsafe { *(cx.cast::<*mut c_void>()) };
      if let Some(scrim) = build_overlay(window, app) {
         push_overlay(sret, scrim);
         register_dismiss("velacord-modal", window, app);
         MODAL_RENDERED.store(true, Ordering::Release);
      }
   });
}

unsafe extern "C" fn settings_layer_detour(
   sret: *mut RawAnyElement,
   layer: *mut c_void,
   window: *mut c_void,
   cx: *mut c_void,
) -> *mut RawAnyElement {
   let app = if cx.is_null() {
      ptr::null_mut()
   } else {
      unsafe { *(cx.cast::<*mut c_void>()) }
   };
   #[cfg(any(x86_desktop, target_os = "macos"))]
   unsafe {
      crate::redraw::observe_app(app);
      crate::redraw::capture(crate::redraw::Target::Overlays, window);
   }
   let Some(orig) = ORIG_SETTINGS_LAYER.get().copied() else {
      return sret;
   };
   let out = unsafe { orig(sret, layer, window, cx) };
   SETTINGS_AT.store(gpui::now_ms().max(1), Ordering::Release);
   let modal = MODAL_OPEN.load(Ordering::Acquire);
   if !modal {
      IN_SETTINGS.store(false, Ordering::Release);
   }
   if sret.is_null() || cx.is_null() {
      return out;
   }
   if modal {
      IN_SETTINGS.store(true, Ordering::Release);
   }
   let _ = std::panic::catch_unwind(|| {
      let (scrim, notices) = gpui::with_app(app, || {
         let scrim = if modal {
            build_overlay(window, app)
         } else {
            None
         };
         if scrim.is_some() {
            register_dismiss("velacord-modal-over-settings", window, app);
         }
         let notices = unsafe { crate::notices::build(window, app) };
         (scrim, notices)
      });
      if scrim.is_none() && notices.is_none() {
         return;
      }
      if scrim.is_some() {
         MODAL_RENDERED.store(true, Ordering::Release);
      }
      let Some(mut over) = gpui::raw_div() else {
         return;
      };
      gpui::style_div(&mut over, |s| {
         s.set(s.at.position, POSITION_ABSOLUTE);
         s.lengths(&s.at.inset, gpui_px(0.0));
         s.lengths(&s.at.size, W_FULL);
      });
      let mut settings = unsafe { ptr::read(sret) };
      if !gpui::push_any(&mut over, &mut settings) {
         unsafe { ptr::write(sret, settings) };
         return;
      }
      for layer in [scrim, notices].into_iter().flatten() {
         over = gpui::push_div(over, layer);
      }
      gpui::write_any(over, sret);
   });
   out
}

const WHITE_SPACE_NOWRAP: u8 = 1;
const FLEX_NOWRAP: u8 = 0;
const OVERFLOW_HIDDEN: u8 = 2;
const FLEX_WRAP: u8 = 1;
const OVERFLOW_SCROLL: u8 = 3;
const SLIDER_BUBBLE_ROOM: f32 = 6.0;
const POSITION_ABSOLUTE: u8 = 1;
const DISPLAY_FLEX: u8 = 1;
const ALIGN_CENTER: u8 = 4;
const ALIGN_START: u8 = 2;
const ALIGN_STRETCH: u8 = 6;
const JUSTIFY_END: u8 = 3;
const SIDE_PANEL: u8 = 4;

const EDITOR_ROWS: u8 = 30;
const CODE_PLACEHOLDER: &str = "// Plugin JavaScript source...";
const SETTING_ROWS: u8 = 8;

fn set_mono_font(s: &Style, font_px: f32, line_px: f32) {
   s.length(s.at.font_size, gpui_px(font_px));
   s.length(s.at.line_height, gpui_px(line_px));
   s.shared_string(s.at.font_family, SharedString::from_static(MONO_FONT));
   s.set(s.at.white_space, WHITE_SPACE_NOWRAP);
}

fn div_with_id(msym: &ModalSymbols, mut div: RawDiv, id: &str) -> RawDiv {
   let id_s = intern_str(id);
   let mut out = RawDiv::zeroed();
   unsafe { (msym.div_id)(&raw mut out, &raw mut div, id_s.as_ptr(), id_s.len()) };
   out
}

#[cfg(x86_desktop)]
pub fn supports_div_id() -> bool {
   MODAL_SYM.get().is_some()
}

#[cfg(x86_desktop)]
pub fn set_div_id(div: &mut RawDiv, id: &str) -> bool {
   let Some(symbols) = MODAL_SYM.get() else {
      return false;
   };
   *div = div_with_id(symbols, std::mem::replace(div, RawDiv::zeroed()), id);
   true
}

fn make_modal_button(
   id: &str,
   label: &str,
   variant: BtnVariant,
   size: BtnSize,
   action: ModalAction,
) -> Option<RawButton> {
   let action_id = register_modal_action(action);
   gpui::build_raw_button(
      id,
      label,
      variant,
      size,
      &raw const MODAL_BTN_VTBL,
      action_id,
   )
}

fn push_modal_button(
   parent: RawDiv,
   id: &str,
   label: &str,
   variant: BtnVariant,
   size: BtnSize,
   action: ModalAction,
) -> RawDiv {
   let Some(btn) = make_modal_button(id, label, variant, size, action) else {
      return parent;
   };
   gpui::push_raw_button(parent, btn)
}

fn mono_span(text: &str, argb: u32) -> Option<RawDiv> {
   mono_div(gpui::str_to_any(text)?, argb)
}

fn code_text(text: &str, key: &mut u64) -> Option<RawAnyElement> {
   if crate::selectable::ready() {
      *key += 1;
      crate::selectable::text(text, *key)
   } else {
      gpui::str_to_any(text)
   }
}

fn mono_div(mut any: RawAnyElement, argb: u32) -> Option<RawDiv> {
   let mut d = gpui::raw_div()?;
   let hsla = argb_to_hsla(argb);
   gpui::style_div(&mut d, |s| {
      set_mono_font(s, 12.5, 18.0);
      s.hsla(s.at.text_color, hsla);
      s.float(s.at.flex_shrink, 0.0);
   });
   if !gpui::push_any(&mut d, &mut any) {
      return None;
   }
   Some(d)
}

const IMAGE_CORNER_PX: f32 = 10.0;

const INLINE_LIMIT: usize = 8 << 10;

static SPILLED: LazyLock<Mutex<HashMap<(usize, u64), Option<String>>>> =
   LazyLock::new(|| Mutex::new(HashMap::new()));

fn spilled(url: &str) -> Option<String> {
   if url.len() < INLINE_LIMIT || !url.starts_with("data:") {
      return None;
   }
   let bytes = url.as_bytes();
   let edge = |part: &[u8]| part.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, &byte| {
      (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
   });
   let key = (url.len(), edge(&bytes[..256]) ^ edge(&bytes[bytes.len() - 1024..]).rotate_left(1));
   let mut known = SPILLED.lock().unwrap_or_else(PoisonError::into_inner);
   if let Some(found) = known.get(&key) {
      return found.clone();
   }
   let made = (|| {
      use base64::Engine as _;
      let (head, body) = url.split_once(',')?;
      let kind = head.strip_prefix("data:")?.split(';').next()?;
      let ext = kind.strip_prefix("image/").unwrap_or("bin");
      let data = base64::engine::general_purpose::STANDARD.decode(body).ok()?;
      let dir = crate::image_server::folder();
      std::fs::create_dir_all(&dir).ok()?;
      let path = dir.join(format!("{:x}-{:x}.{ext}", key.0, key.1));
      if !path.exists() {
         std::fs::write(&path, data).ok()?;
      }
      crate::image_server::url(&path.file_name()?.to_string_lossy())
   })();
   known.insert(key, made.clone());
   made
}

fn image_div(url: &str, width: u32, height: u32) -> Option<RawDiv> {
   let px = |len: u32| f32::from(u16::try_from(len).unwrap_or(u16::MAX));
   let (wide, tall) = (px(width), px(height));
   let radius = (wide.min(tall) / 5.0).clamp(4.0, IMAGE_CORNER_PX);
   let local = spilled(url);
   let mut image = gpui::image_any(local.as_deref().unwrap_or(url), wide, tall, radius)?;
   let mut wrap = gpui::raw_div()?;
   gpui::push_any(&mut wrap, &mut image).then_some(wrap)
}

fn col_text() -> u32 {
   crate::mana_theme::color_to_argb(crate::mana_theme::velacord_palette().text)
}

fn weighted_text(text: &str, argb: u32, font_px: f32, weight: f32) -> Option<RawDiv> {
   let mut d = gpui::raw_div()?;
   gpui::style_div(&mut d, |s| {
      s.length(s.at.font_size, gpui_px(font_px));
      s.length(s.at.line_height, gpui_px(font_px + 5.0));
      s.hsla(s.at.text_color, argb_to_hsla(argb));
      if let Some(field) = s.at.font_weight {
         s.float(field, weight);
      }
   });
   let mut any = gpui::str_to_any(text)?;
   gpui::push_any(&mut d, &mut any).then_some(d)
}

fn card_div(accent: Option<u32>) -> Option<RawDiv> {
   let fill = accent.map_or([0.0, 0.0, 1.0, 0.035], |rgb| {
      let [h, s, l, _] = argb_to_hsla(0xFF00_0000 | rgb);
      [h, s, l, 0.09]
   });
   let mut card = gpui::v_stack(12.0)?;
   gpui::style_div(&mut card, |s| {
      s.length(s.at.size[0], W_FULL);
      s.lengths(&s.at.padding, gpui_px(14.0));
      s.lengths(&s.at.corner_radii, gpui_px(14.0));
      s.solid_background(fill);
   });
   Some(card)
}

fn card_title(title: &str, accent: Option<u32>) -> Option<RawDiv> {
   let mut row = gpui::h_row(8.0, false)?;
   gpui::style_div(&mut row, |s| s.set(s.at.align_items, ALIGN_CENTER));
   if let Some(rgb) = accent {
      let mut dot = gpui::raw_div()?;
      gpui::style_div(&mut dot, |s| {
         s.length(s.at.size[0], gpui_px(8.0));
         s.length(s.at.size[1], gpui_px(8.0));
         s.lengths(&s.at.corner_radii, gpui_px(3.0));
         s.solid_background(argb_to_hsla(0xFF00_0000 | rgb));
      });
      row = gpui::push_div(row, dot);
   }
   Some(gpui::push_div(row, weighted_text(title, col_text(), 14.0, 650.0)?))
}

fn stat_div(label: &str, value: &str, hint: Option<&str>, accent: Option<u32>) -> Option<RawDiv> {
   let mut tile = gpui::v_stack(3.0)?;
   gpui::style_div(&mut tile, |s| {
      s.length(s.at.min_size[0], gpui_px(120.0));
      s.length(s.at.padding[0], gpui_px(12.0));
      s.length(s.at.padding[2], gpui_px(12.0));
      s.length(s.at.padding[1], gpui_px(14.0));
      s.length(s.at.padding[3], gpui_px(14.0));
      s.lengths(&s.at.corner_radii, gpui_px(10.0));
      s.solid_background([0.0, 0.0, 0.0, 0.22]);
   });
   tile = gpui::push_div(tile, weighted_text(&label.to_uppercase(), col_muted(), 10.5, 700.0)?);
   let shade = accent.map_or_else(col_text, |rgb| 0xFF00_0000 | rgb);
   tile = gpui::push_div(tile, weighted_text(value, shade, 22.0, 750.0)?);
   if let Some(hint) = hint.filter(|hint| !hint.is_empty()) {
      tile = gpui::push_div(tile, plain_text_div(hint, Some(col_muted()), 12.0)?);
   }
   Some(tile)
}

fn plain_text_div(text: &str, argb: Option<u32>, font_px: f32) -> Option<RawDiv> {
   plain_div(gpui::str_to_any(text)?, argb, font_px)
}

fn plain_div(mut any: RawAnyElement, argb: Option<u32>, font_px: f32) -> Option<RawDiv> {
   let mut d = gpui::raw_div()?;
   gpui::style_div(&mut d, |s| {
      s.length(s.at.font_size, gpui_px(font_px));
      s.length(s.at.line_height, gpui_px(font_px + 5.0));
      if let Some(argb) = argb {
         s.hsla(s.at.text_color, argb_to_hsla(argb));
      }
   });
   if !gpui::push_any(&mut d, &mut any) {
      return None;
   }
   Some(d)
}

fn coalesce<'a>(tokens: impl Iterator<Item = (u32, &'a str)>) -> Vec<(u32, String)> {
   let mut spans: Vec<(u32, String)> = Vec::new();
   for (color, tok) in tokens {
      let blank = tok.trim().is_empty();
      match spans.last_mut() {
         Some((last, text)) if blank || *last == color || text.trim().is_empty() => {
            if !blank {
               *last = color;
            }
            text.push_str(tok);
         },
         _ => spans.push((color, tok.to_owned())),
      }
   }
   spans
}

fn code_colors() -> (u32, &'static SyntaxColors) {
   let pal = crate::mana_theme::velacord_palette();
   let syntax = if pal.bg_code.relative_luminance() > 0.35 {
      &SYNTAX_LIGHT
   } else {
      &SYNTAX_DARK
   };
   (crate::mana_theme::color_to_argb(pal.text), syntax)
}

const fn js_color(kind: Kind, syntax: &SyntaxColors, plain: u32) -> u32 {
   match kind {
      Kind::Keyword => syntax.keyword,
      Kind::String => syntax.string,
      Kind::Number => syntax.number,
      Kind::Comment => syntax.comment,
      Kind::Plain => plain,
   }
}

pub fn sideways(id: &str, width: f32, height: f32) -> Option<RawDiv> {
   let mut row = div_with_id(MODAL_SYM.get()?, gpui::h_row(0.0, false)?, id);
   gpui::style_div(&mut row, |s| {
      s.length(s.at.size[0], gpui_px(width));
      s.length(s.at.size[1], gpui_px(height));
      s.set(s.at.overflow_x, OVERFLOW_SCROLL);
      s.set(s.at.align_items, ALIGN_CENTER);
   });
   Some(row)
}

fn code_frame(msym: &ModalSymbols, box_id: &str, monospace: bool) -> Option<RawDiv> {
   let pal = crate::mana_theme::velacord_palette();
   let mut box_div = gpui::v_stack(1.0)?;
   box_div = div_with_id(msym, box_div, box_id);
   gpui::style_div(&mut box_div, |s| {
      s.solid_background(crate::mana_theme::color_to_hsla(pal.bg_code, Some(1.0)));
      s.lengths(&s.at.border_widths, gpui_px(1.0));
      s.lengths(&s.at.corner_radii, gpui_px(8.0));
      s.lengths(&s.at.padding, gpui_px(12.0));
      s.length(s.at.size[0], W_FULL);
      s.hsla(
         s.at.border_color,
         crate::mana_theme::color_to_hsla(pal.border, Some(0.35)),
      );
      s.set(s.at.overflow_x, OVERFLOW_SCROLL);
      if let Some(restrict) = s.at.restrict_scroll {
         s.set(restrict, 1);
      }
      s.set(s.at.align_items, ALIGN_START);
      if monospace {
         set_mono_font(s, 12.5, 18.0);
      }
   });
   Some(box_div)
}

fn build_code_box(
   msym: &ModalSymbols,
   box_id: &str,
   text: &str,
   monospace: bool,
   do_highlight: bool,
) -> Option<RawDiv> {
   let (plain, syntax) = code_colors();
   let mut box_div = code_frame(msym, box_id, monospace)?;
   let mut key = 0;
   let span = |text: &str, argb: u32, key: &mut u64| mono_div(code_text(text, key)?, argb);

   let is_json = do_highlight && highlight::looks_like_json(text);
   for (idx, line) in text.split('\n').enumerate() {
      let line = line.strip_suffix('\r').unwrap_or(line);
      if line.is_empty() {
         if let Some(sp) = span(" ", plain, &mut key) {
            box_div = gpui::push_div(box_div, sp);
         }
         continue;
      }
      if do_highlight && idx < MAX_HIGHLIGHT_LINES {
         let Some(mut row) = gpui::h_row(0.0, false) else {
            continue;
         };
         gpui::style_div(&mut row, |s| {
            s.set(s.at.white_space, WHITE_SPACE_NOWRAP);
            s.set(s.at.flex_wrap, FLEX_NOWRAP);
         });
         let spans = if is_json {
            coalesce(highlight::json(line).into_iter().map(|(kind, tok)| {
               let color = match kind {
                  JsonKind::Key => syntax.key,
                  JsonKind::String => syntax.string,
                  JsonKind::Number => syntax.number,
                  JsonKind::Bool => syntax.bool_,
                  JsonKind::Null => syntax.null,
                  JsonKind::Punctuation => syntax.punct,
                  JsonKind::Plain => plain,
               };
               (color, tok)
            }))
         } else {
            coalesce(
               highlight::js(line)
                  .into_iter()
                  .map(|(kind, tok)| (js_color(kind, syntax, plain), tok)),
            )
         };
         for (color, text) in &spans {
            if let Some(span) = span(text, *color, &mut key) {
               row = gpui::push_div(row, span);
            }
         }
         box_div = gpui::push_div(box_div, row);
      } else if monospace {
         if let Some(span) = span(line, plain, &mut key) {
            box_div = gpui::push_div(box_div, span);
         }
      } else if let Some(div) =
         code_text(line, &mut key).and_then(|any| plain_div(any, Some(plain), 13.0))
      {
         box_div = gpui::push_div(box_div, div);
      }
   }
   Some(box_div)
}

fn push_code_box(mut parent: RawDiv, code: RawDiv, id: &str, page: u64, key: u64) -> RawDiv {
   if crate::selectable::ready() {
      let mut region = crate::selectable::code_box(code, id, page, key);
      gpui::push_any(&mut parent, &mut region);
      parent
   } else {
      gpui::push_div(parent, code)
   }
}

const TAB: &str = "    ";

#[derive(Clone, Debug, PartialEq, Eq)]
struct CodeLines {
   text:   Vec<String>,
   tokens: Vec<Vec<(Kind, String)>>,
}

impl CodeLines {
   fn of(code: &str) -> Self {
      let code = code.replace("\r\n", "\n");
      let mut tokens: Vec<Vec<(Kind, String)>> = vec![Vec::new()];
      for (kind, token) in highlight::js(&code) {
         for (idx, piece) in token.split('\n').enumerate() {
            if idx > 0 {
               tokens.push(Vec::new());
            }
            let Some(line) = tokens.last_mut().filter(|_| !piece.is_empty()) else {
               continue;
            };
            let piece = piece.replace('\t', TAB);
            match line.last_mut() {
               Some((last, text)) if *last == kind => text.push_str(&piece),
               _ => line.push((kind, piece)),
            }
         }
      }
      Self {
         text: code.split('\n').map(str::to_owned).collect(),
         tokens,
      }
   }
}

fn caret_indent(line: &str, column: usize) -> usize {
   line
      .chars()
      .take(column.saturating_sub(1))
      .map(|c| if c == '\t' { TAB.len() } else { 1 })
      .sum()
}

fn numbered_code_box(
   msym: &ModalSymbols,
   box_id: &str,
   first: usize,
   code: &CodeLines,
   caret: Option<(usize, usize)>,
) -> Option<RawDiv> {
   let (plain, syntax) = code_colors();
   let mut box_div = code_frame(msym, box_id, true)?;
   let width = (first + code.tokens.len()).saturating_sub(1).to_string().len();
   for (idx, spans) in code.tokens.iter().enumerate() {
      let number = first + idx;
      let failing = caret.filter(|&(line, _)| line == number);
      let Some(mut row) = gpui::h_row(0.0, false) else {
         continue;
      };
      gpui::style_div(&mut row, |s| {
         s.set(s.at.white_space, WHITE_SPACE_NOWRAP);
         s.set(s.at.flex_wrap, FLEX_NOWRAP);
      });
      let gutter_color = if failing.is_some() {
         col_error()
      } else {
         col_muted()
      };
      if let Some(gutter) = mono_span(&format!("{number:>width$}  "), gutter_color) {
         row = gpui::push_div(row, gutter);
      }
      if idx < MAX_HIGHLIGHT_LINES {
         for (kind, text) in spans {
            if let Some(span) = mono_span(text, js_color(*kind, syntax, plain)) {
               row = gpui::push_div(row, span);
            }
         }
      } else {
         let text: String = spans.iter().map(|(_, text)| text.as_str()).collect();
         if let Some(span) = mono_span(&text, plain) {
            row = gpui::push_div(row, span);
         }
      }
      box_div = gpui::push_div(box_div, row);
      if let Some((_, column)) = failing {
         let line = code.text.get(idx).map_or("", String::as_str);
         let pad = width + 2 + caret_indent(line, column);
         if let Some(mark) = mono_span(&format!("{:pad$}^", ""), col_error()) {
            box_div = gpui::push_div(box_div, mark);
         }
      }
   }
   Some(box_div)
}

#[expect(clippy::too_many_lines, reason = "one arm per section kind")]
fn build_page_body(
   msym: &ModalSymbols,
   spec: &PageModalSpec,
   page: u64,
   window: *mut c_void,
   app: *mut c_void,
) -> Option<RawDiv> {
   let mut body = gpui::v_stack(14.0)?;
   gpui::style_div(&mut body, |s| s.length(s.at.size[0], W_FULL));
   for (sec_idx, section) in spec.sections.iter().enumerate() {
      match section {
         ModalSection::Buttons { title, buttons } => {
            let mut block = titled_block(8.0, None, title.as_deref())?;
            let mut row = gpui::h_row(8.0, false)?;
            gpui::style_div(&mut row, |s| s.set(s.at.flex_wrap, FLEX_WRAP));
            for (btn_idx, b) in buttons.iter().enumerate() {
               row = push_modal_button(
                  row,
                  &format!("velacord-modal-btn-{sec_idx}-{btn_idx}"),
                  &b.label,
                  if b.danger {
                     BtnVariant::Critical
                  } else if b.primary {
                     BtnVariant::Primary
                  } else {
                     BtnVariant::Secondary
                  },
                  BtnSize::Small,
                  ModalAction::PageButton(Arc::clone(&b.on_press)),
               );
            }
            block = gpui::push_div(block, row);
            body = gpui::push_div(body, block);
         },
         ModalSection::Footer(_) | ModalSection::Dialog { .. } => {},
         ModalSection::Text { title, text } => {
            let mut block = titled_block(6.0, None, title.as_deref())?;
            for line in text.lines() {
               if let Some(d) = plain_text_div(line, None, 13.5) {
                  block = gpui::push_div(block, d);
               }
            }
            body = gpui::push_div(body, block);
         },
         ModalSection::Notice {
            title,
            text,
            danger,
         } => {
            let mut block = gpui::v_stack(6.0)?;
            let pal = crate::mana_theme::velacord_palette();
            gpui::style_div(&mut block, |s| {
               s.length(s.at.size[0], W_FULL);
               s.lengths(&s.at.padding, gpui_px(12.0));
               s.lengths(&s.at.corner_radii, gpui_px(8.0));
               s.lengths(&s.at.border_widths, gpui_px(1.0));
               if *danger {
                  s.solid_background(crate::mana_theme::color_to_hsla(pal.danger, Some(0.10)));
                  s.hsla(
                     s.at.border_color,
                     crate::mana_theme::color_to_hsla(pal.danger, Some(0.42)),
                  );
               } else {
                  s.solid_background(crate::mana_theme::color_to_hsla(pal.text, Some(0.03)));
                  s.hsla(
                     s.at.border_color,
                     crate::mana_theme::color_to_hsla(pal.border, Some(0.24)),
                  );
               }
            });
            let title_color = danger.then_some(crate::mana_theme::color_to_argb(pal.danger));
            if !title.is_empty()
               && let Some(heading) = plain_text_div(title, title_color, 14.0)
            {
               block = gpui::push_div(block, heading);
            }
            for line in text.lines() {
               if let Some(paragraph) = plain_text_div(line, None, 13.5) {
                  block = gpui::push_div(block, paragraph);
               }
            }
            body = gpui::push_div(body, block);
         },
         ModalSection::Code {
            title,
            text,
            monospace,
            highlight,
         } => {
            let mut block = titled_block(6.0, None, title.as_deref())?;
            let id = format!("velacord-code-{sec_idx}");
            if let Some(code_box) = build_code_box(msym, &id, text, *monospace, *highlight) {
               block = push_code_box(block, code_box, &id, page, sec_idx as u64);
            }
            body = gpui::push_div(body, block);
         },
         ModalSection::Switch {
            id,
            label,
            description,
            checked,
            on_toggle,
         } => {
            let action = register_modal_action(ModalAction::Switch(Arc::clone(on_toggle)));
            if let Some(row) = gpui::build_raw_switch(
               id,
               label,
               description.as_deref(),
               *checked,
               &raw const MODAL_SWITCH_VTBL,
               action,
            ) {
               body = gpui::push_div(body, row);
            }
         },
         ModalSection::Select {
            id,
            label,
            description,
            chosen,
            open,
            checks,
            toggle,
            options,
         } => {
            let block = titled_block(6.0, Some(label), description.as_deref())?;
            let select = Select {
               id,
               chosen,
               open: *open,
               checks: *checks,
               toggle,
               options,
            };
            body = gpui::push_div(body, select.push(block));
         },
         ModalSection::Field {
            id,
            label,
            description,
            initial,
            multiline,
            on_change,
         } => {
            let field = PageFieldSpec {
               id,
               initial,
               placeholder: "",
               multiline: *multiline,
               on_change,
            };
            let block = field_block(window, app, label, description.as_deref(), &field)?;
            body = gpui::push_div(body, block);
         },
         ModalSection::Badges(badges) => {
            if let Some(row) = badge_row(badges) {
               body = gpui::push_div(body, row);
            }
         },
         ModalSection::Rows {
            title,
            description,
            rows,
            empty,
         } => {
            let mut block = titled_block(8.0, title.as_deref(), description.as_deref())?;
            if rows.is_empty()
               && let Some(line) = empty
                  .as_deref()
                  .and_then(|empty| plain_text_div(empty, Some(col_muted()), 13.0))
            {
               block = gpui::push_div(block, line);
            }
            for (row_idx, row) in rows.iter().enumerate() {
               if let Some(line) = modal_row(row, &format!("velacord-row-{sec_idx}-{row_idx}")) {
                  block = gpui::push_div(block, line);
               }
            }
            body = gpui::push_div(body, block);
         },
         ModalSection::AddField {
            id,
            placeholder,
            on_change,
            add,
         } => {
            let mut row = gpui::h_row(8.0, false)?;
            let field = PageFieldSpec {
               id,
               initial: "",
               placeholder,
               multiline: false,
               on_change,
            };
            if let Some(mut element) = unsafe { page_field(window, app, &field) } {
               let mut wrap = gpui::raw_div()?;
               gpui::style_div(&mut wrap, |s| {
                  s.length(s.at.size[0], W_FULL);
                  s.length(s.at.min_size[0], gpui_px(0.0));
                  s.float(s.at.flex_shrink, 1.0);
               });
               if gpui::push_any(&mut wrap, &mut element) {
                  row = gpui::push_div(row, wrap);
               }
            }
            row = push_modal_button(
               row,
               &format!("{id}-add"),
               &add.label,
               BtnVariant::Primary,
               BtnSize::Small,
               ModalAction::PageButton(Arc::clone(&add.on_press)),
            );
            body = gpui::push_div(body, row);
         },
         ModalSection::Tree {
            page,
            root,
            on_event,
         } => {
            let tree = Tree {
               msym,
               page: *page,
               on_event,
               window,
               app,
            };
            if let Some(div) = tree.build(root) {
               body = gpui::push_div(body, div);
            }
         },
      }
   }
   Some(body)
}

struct Select<'a> {
   id:      &'a str,
   chosen:  &'a str,
   open:    bool,
   checks:  bool,
   toggle:  &'a OnPress,
   options: &'a [(String, bool, OnPress)],
}

impl Select<'_> {
   fn push(&self, mut block: RawDiv) -> RawDiv {
      let options = self.options;
      if !self.checks && gpui::supports_push_any() {
         let labels: Vec<&str> = options.iter().map(|(label, ..)| label.as_str()).collect();
         let picked = options.iter().position(|(_, chosen, _)| *chosen);
         let presses = options.iter().map(|(.., press)| Arc::clone(press)).collect();
         let action = register_modal_action(ModalAction::Select(presses));
         if let Some(mut select) =
            gpui::native_select(self.id, &labels, picked, &raw const MODAL_SELECT_VTBL, action)
            && gpui::push_any(&mut block, &mut select)
         {
            return block;
         }
      }
      let labels: Vec<(&str, bool)> = options
         .iter()
         .map(|(label, chosen, _)| (label.as_str(), *chosen))
         .collect();
      let pressable = |mut div: RawDiv, at: Option<usize>| {
         let press = at.map_or(self.toggle, |at| &options[at].2);
         let action = register_modal_action(ModalAction::PageButton(Arc::clone(press)));
         gpui::pointing(&mut div);
         if !listen_mouse_down(&mut div, (action + 1) as *mut u8, &MODAL_PRESS_VTBL)
            && !SELECT_UNPRESSABLE.swap(true, Ordering::Relaxed)
         {
            log::warn!("desktop modal: no mouse-down listener, selects can't be pressed");
         }
         div
      };
      if let Some((picker, menu)) =
         gpui::dropdown(self.chosen, self.open, &labels, self.checks, pressable)
      {
         block = gpui::push_div(block, picker);
         if let Some(menu) = menu {
            block = gpui::push_div(block, menu);
         }
      }
      block
   }
}

static OPEN_SELECTS: Mutex<BTreeSet<(u64, u32)>> = Mutex::new(BTreeSet::new());

struct Tree<'a> {
   msym:     &'a ModalSymbols,
   page:     u64,
   on_event: &'a Arc<dyn Fn(PageEvent) + Send + Sync>,
   window:   *mut c_void,
   app:      *mut c_void,
}

impl Tree<'_> {
   fn id(&self, node: &PageNode) -> String {
      format!("velacord-tree-{}-{}", self.page, node.key)
   }

   fn children(&self, mut div: RawDiv, node: &PageNode) -> RawDiv {
      for child in &node.children {
         if let Some(drawn) = self.build(child) {
            div = gpui::push_div(div, drawn);
         }
      }
      div
   }

   fn build(&self, node: &PageNode) -> Option<RawDiv> {
      match &node.kind {
         PageKind::Row { gap, align, wrap } => {
            let mut row = gpui::h_row(gap.px(), false)?;
            let tiles = !node.children.is_empty()
               && node.children.iter().all(|child| matches!(child.kind, PageKind::Stat { .. }));
            gpui::style_div(&mut row, |s| {
               s.set(s.at.align_items, align_items(*align));
               s.set(
                  s.at.flex_wrap,
                  if *wrap && !tiles { FLEX_WRAP } else { FLEX_NOWRAP },
               );
               if tiles {
                  s.length(s.at.size[0], W_FULL);
                  s.set(s.at.align_items, align_items(Align::Stretch));
               }
            });
            if !tiles {
               return Some(self.children(row, node));
            }
            #[allow(clippy::cast_precision_loss)]
            let share = 1.0 / node.children.len() as f32;
            for child in &node.children {
               if let Some(mut tile) = self.build(child) {
                  gpui::style_div(&mut tile, |s| {
                     s.length(s.at.size[0], gpui::fraction(share));
                     s.length(s.at.min_size[0], gpui_px(0.0));
                     s.float(s.at.flex_shrink, 1.0);
                  });
                  row = gpui::push_div(row, tile);
               }
            }
            Some(row)
         },
         PageKind::Column { gap, align } => {
            let mut column = gpui::v_stack(gap.px())?;
            let figure = node
               .children
               .first()
               .is_some_and(|first| matches!(first.kind, PageKind::Image { .. }));
            gpui::style_div(&mut column, |s| {
               if figure {
                  s.float(s.at.flex_shrink, 0.0);
               } else {
                  s.length(s.at.size[0], W_FULL);
               }
               s.set(s.at.align_items, align_items(*align));
            });
            Some(self.children(column, node))
         },
         PageKind::Scroll {
            max_height,
            columns,
         } => {
            let mut scroll = gpui::v_stack(8.0)?;
            gpui::style_div(&mut scroll, |s| {
               s.length(s.at.size[0], W_FULL);
               if let Some(height) = max_height {
                  let height = f32::from(u16::try_from(*height).unwrap_or(u16::MAX));
                  s.length(s.at.max_size[1], gpui_px(height));
                  s.set(s.at.overflow_y, OVERFLOW_SCROLL);
               }
            });
            if max_height.is_some() {
               scroll = div_with_id(self.msym, scroll, &self.id(node));
            }
            if *columns <= 1 {
               return Some(self.children(scroll, node));
            }
            for chunk in node.children.chunks(usize::from(*columns)) {
               let mut row = gpui::h_row(8.0, false)?;
               for child in chunk {
                  if let Some(drawn) = self.build(child) {
                     row = gpui::push_div(row, drawn);
                  }
               }
               scroll = gpui::push_div(scroll, row);
            }
            Some(scroll)
         },
         PageKind::Text { text, style, color } => self.text(node, text, *style, *color),
         PageKind::Button {
            label,
            icon,
            style,
            active,
            disabled,
         } => {
            if matches!(style, ButtonStyle::Ghost | ButtonStyle::Pill | ButtonStyle::Icon)
               && gpui::supports_hover_style()
               && let Some(soft) =
                  self.soft_button(node, label, icon.as_ref(), *style, *active, *disabled)
            {
               return Some(soft);
            }
            self.button(node, label, *style, *active, *disabled)
         },
         PageKind::Input {
            text,
            placeholder,
            multiline,
            ..
         } => self.input(node, text, placeholder, *multiline),
         PageKind::Toggle { label, on } => {
            let on_event = Arc::clone(self.on_event);
            let key = node.key;
            let action = register_modal_action(ModalAction::Switch(Arc::new(move |on| {
               on_event(PageEvent::Toggled(key, on));
            })));
            gpui::build_raw_switch(
               &self.id(node),
               label,
               None,
               *on,
               &raw const MODAL_SWITCH_VTBL,
               action,
            )
         },
         PageKind::Icon(icon @ (IconSpec::Svg(_) | IconSpec::Mana(_))) => {
            let path = crate::icons::path(icon)?;
            let mut icon = gpui::svg_any(path, gpui_px(20.0), argb_to_hsla(col_muted()))?;
            let mut wrap = gpui::raw_div()?;
            gpui::push_any(&mut wrap, &mut icon).then_some(wrap)
         },
         PageKind::Divider => {
            let mut line = gpui::raw_div()?;
            let pal = crate::mana_theme::velacord_palette();
            gpui::style_div(&mut line, |s| {
               s.length(s.at.size[0], W_FULL);
               s.length(s.at.size[1], gpui_px(1.0));
               s.solid_background(crate::mana_theme::color_to_hsla(pal.bg_code, Some(1.0)));
            });
            Some(line)
         },
         PageKind::Icon(IconSpec::Url(url)) => image_div(url, 20, 20),
         PageKind::Image {
            url,
            width,
            height,
            pressable,
         } => {
            let mut image = image_div(url, *width, *height)?;
            if *pressable {
               let key = node.key;
               let on_event = Arc::clone(self.on_event);
               let action = register_modal_action(ModalAction::PageButton(Arc::new(move || {
                  on_event(PageEvent::Pressed(key));
               })));
               gpui::pointing(&mut image);
               listen_mouse_down(&mut image, (action + 1) as *mut u8, &MODAL_PRESS_VTBL);
            }
            Some(image)
         },
         PageKind::Select { entries, selected } => self.select(node, entries, selected.as_deref()),
         _ => self.discords(node),
      }
   }

   fn discords(&self, node: &PageNode) -> Option<RawDiv> {
      match &node.kind {
         PageKind::Segmented { entries, selected } => {
            self.segmented(node, entries, selected.as_deref())
         },
         PageKind::Radio { entries, selected } => {
            let labels: Vec<&str> = entries.iter().map(|entry| entry.label.as_str()).collect();
            let picked = entries
               .iter()
               .position(|entry| selected.as_deref() == Some(entry.value.as_str()));
            let action = register_modal_action(ModalAction::Select(self.picks(node, entries)));
            let mut group = gpui::hosted::radio(
               "velacord-radio",
               self.element_key(node),
               &labels,
               picked,
               &raw const MODAL_SELECT_VTBL,
               action,
            )?;
            let mut wrap = gpui::raw_div()?;
            gpui::style_div(&mut wrap, |s| s.length(s.at.size[0], W_FULL));
            gpui::push_any(&mut wrap, &mut group).then_some(wrap)
         },
         PageKind::Checkbox { label, checked } => {
            let on_event = Arc::clone(self.on_event);
            let key = node.key;
            let action = register_modal_action(ModalAction::Switch(Arc::new(move |on| {
               on_event(PageEvent::Toggled(key, on));
            })));
            let mut checkbox = gpui::hosted::checkbox(
               &self.id(node),
               label,
               *checked,
               &raw const MODAL_SWITCH_VTBL,
               action,
            )?;
            let mut row = gpui::h_row(0.0, false)?;
            gpui::push_any(&mut row, &mut checkbox).then_some(row)
         },
         PageKind::Badge { text, color } if gpui::supports_hover_style() => {
            let shade = color.map_or_else(col_muted, |rgb| 0xFF00_0000 | rgb);
            let [h, s, l, _] = argb_to_hsla(shade);
            let mut pill = gpui::h_row(0.0, false)?;
            gpui::style_div(&mut pill, |st| {
               st.float(st.at.flex_shrink, 0.0);
               st.length(st.at.padding[0], gpui_px(1.0));
               st.length(st.at.padding[2], gpui_px(1.0));
               st.length(st.at.padding[1], gpui_px(6.0));
               st.length(st.at.padding[3], gpui_px(6.0));
               st.lengths(&st.at.corner_radii, gpui_px(4.0));
               st.solid_background([h, s, l, 0.16]);
            });
            Some(gpui::push_div(pill, weighted_text(&text.to_uppercase(), shade, 10.0, 700.0)?))
         },
         PageKind::Badge { text, color } => {
            let mut badge = gpui::hosted::badge(text, color.map(|rgb| rgb << 8 | 0xFF))?;
            let mut row = gpui::h_row(0.0, false)?;
            gpui::push_any(&mut row, &mut badge).then_some(row)
         },
         PageKind::Card { title, accent } => {
            let mut card = card_div(*accent)?;
            if let Some(title) = title {
               card = gpui::push_div(card, card_title(title, *accent)?);
            }
            Some(self.children(card, node))
         },
         PageKind::Stat {
            label,
            value,
            hint,
            accent,
         } => stat_div(label, value, hint.as_deref(), *accent),
         PageKind::Split { side, height } => self.split(node, *side, *height),
         PageKind::ListItem(item) => self.list_item(node, item),
         PageKind::Slider {
            min,
            max,
            step,
            value,
            marks,
         } => self.slider(node, [*min, *max, *step, *value], marks),
         PageKind::Progress { value, label } => {
            let mut bar = gpui::hosted::progress(&self.id(node), *value, label)?;
            let mut wrap = gpui::raw_div()?;
            gpui::style_div(&mut wrap, |s| s.length(s.at.size[0], W_FULL));
            gpui::push_any(&mut wrap, &mut bar).then_some(wrap)
         },
         _ => None,
      }
   }

   fn split(&self, node: &PageNode, side: u32, height: Option<u32>) -> Option<RawDiv> {
      let px = |len: u32| gpui_px(f32::from(u16::try_from(len).unwrap_or(u16::MAX)));
      let mut row = gpui::h_row(14.0, false)?;
      gpui::style_div(&mut row, |s| {
         s.length(s.at.size[0], W_FULL);
         s.set(s.at.align_items, ALIGN_STRETCH);
         if let Some(height) = height {
            s.length(s.at.size[1], px(height));
         }
      });
      for (at, child) in node.children.iter().enumerate() {
         let Some(mut part) = self.build(child) else {
            continue;
         };
         if at == 0 {
            gpui::style_div(&mut part, |s| {
               s.length(s.at.size[0], px(side));
               s.float(s.at.flex_shrink, 0.0);
            });
            row = gpui::push_div(row, part);
            continue;
         }
         let pal = crate::mana_theme::velacord_palette();
         let mut line = gpui::raw_div()?;
         gpui::style_div(&mut line, |s| {
            s.length(s.at.size[0], gpui_px(1.0));
            s.float(s.at.flex_shrink, 0.0);
            s.solid_background(crate::mana_theme::color_to_hsla(pal.border, Some(0.5)));
         });
         row = gpui::push_div(row, line);
         gpui::style_div(&mut part, |s| {
            s.length(s.at.size[0], W_FULL);
            s.length(s.at.min_size[0], gpui_px(0.0));
            s.float(s.at.flex_shrink, 1.0);
         });
         row = gpui::push_div(row, part);
      }
      Some(row)
   }

   fn list_item(&self, node: &PageNode, item: &ListItem) -> Option<RawDiv> {
      let pal = crate::mana_theme::velacord_palette();
      let picture = matches!(item.lead, Some(Lead::Picture(_)));
      let reacts = item.pressable || item.profile.is_some() || !item.menu.is_empty();
      let mut row = gpui::h_row(if picture { 10.0 } else { 9.0 }, false)?;
      gpui::style_div(&mut row, |s| {
         s.length(s.at.size[0], W_FULL);
         s.float(s.at.flex_shrink, 0.0);
         s.set(s.at.align_items, ALIGN_CENTER);
         s.pad_xy(if reacts { 8.0 } else { 4.0 }, if picture { 4.0 } else { 5.0 });
         s.lengths(&s.at.corner_radii, gpui_px(6.0));
         if item.active {
            s.solid_background(crate::mana_theme::color_to_hsla(pal.text, Some(0.1)));
         }
      });
      if let Some(lead) = item.lead.as_ref().and_then(list_lead) {
         row = gpui::push_div(row, lead);
      }
      let shade = match item.color {
         Some(rgb) => 0xFF00_0000 | rgb,
         None if item.active || !item.pressable => col_text(),
         None => col_muted(),
      };
      row = gpui::push_div(row, one_line(&item.label, shade, 14.0)?);
      if reacts {
         let action = register_modal_action(ModalAction::ListItem(ListPress {
            key:      node.key,
            on_event: Arc::clone(self.on_event),
            pressed:  item.pressable,
            menu:     item.menu.clone(),
            profile:  item.profile,
         }));
         if !item.active {
            gpui::hover_background(
               &mut row,
               &self.id(node),
               crate::mana_theme::color_to_hsla(pal.text, Some(0.05)),
            );
         }
         gpui::pointing(&mut row);
         listen_mouse_down(&mut row, (action + 1) as *mut u8, &LIST_PRESS_VTBL);
      }
      Some(row)
   }

   fn slider(&self, node: &PageNode, set: [f32; 4], marks: &[SliderMark]) -> Option<RawDiv> {
      let layout = gpui::hosted::slider_state()?;
      let id = self.id(node);
      let mut guard = PAGE_SLIDERS.lock().unwrap_or_else(PoisonError::into_inner);
      let PageSliders {
         live: sliders,
         free,
      } = &mut *guard;
      if !sliders.contains_key(&id) {
         let entity = if let Some(entity) = free.pop() {
            entity
         } else {
            let mut entity = MaybeUninit::<RawEntity>::uninit();
            let made = unsafe {
               gpui::hosted::new_slider_state(entity.as_mut_ptr().cast(), self.app, set[3])
            };
            if !made {
               return None;
            }
            unsafe { entity.assume_init() }
         };
         sliders.insert(id.clone(), PageSliderState {
            entity,
            set: [f32::NAN; 4],
            seen: set[3],
         });
      }
      let slider = sliders.get_mut(&id)?;
      let state = unsafe { field_ptr(self.app, &slider.entity) }.cast::<u8>();
      if state.is_null() || state as usize == 1 {
         return None;
      }
      let [min, max, step, value] = set;
      if slider.set.map(f32::to_bits) == set.map(f32::to_bits) {
         let dragged = unsafe {
            (state.add(layout.tag).cast::<u32>().read_unaligned() == 0)
               .then(|| state.add(layout.value).cast::<f32>().read_unaligned())
         };
         if let Some(dragged) =
            dragged.filter(|&dragged| dragged.to_bits() != slider.seen.to_bits())
         {
            slider.seen = dragged;
            let on_event = Arc::clone(self.on_event);
            let key = node.key;
            page_work(move || on_event(PageEvent::Typed(key, dragged.to_string())));
         }
      } else {
         unsafe {
            state.add(layout.min).cast::<f32>().write_unaligned(min);
            state.add(layout.max).cast::<f32>().write_unaligned(max);
            state.add(layout.step).cast::<f32>().write_unaligned(step);
            state.add(layout.tag).cast::<u32>().write_unaligned(0);
            state.add(layout.value).cast::<f32>().write_unaligned(value);
         }
         slider.set = set;
         slider.seen = value;
      }
      let entity = slider.entity;
      drop(guard);
      let marks = marks
         .iter()
         .map(|mark| (mark.value, mark.label.as_deref()))
         .collect::<Vec<_>>();
      let mut element = unsafe { gpui::hosted::slider(&id, (&raw const entity).cast(), &marks) }?;
      let bubble = !marks.iter().any(|(_, label)| label.is_some());
      let mut wrap = gpui::raw_div()?;
      gpui::style_div(&mut wrap, |s| {
         s.length(s.at.size[0], W_FULL);
         if bubble {
            s.length(s.at.padding[0], gpui_px(SLIDER_BUBBLE_ROOM));
         }
      });
      gpui::push_any(&mut wrap, &mut element).then_some(wrap)
   }

   fn element_key(&self, node: &PageNode) -> u64 {
      self.page << 32 | u64::from(node.key)
   }

   fn picks(&self, node: &PageNode, entries: &[SelectEntry]) -> Vec<OnPress> {
      entries
         .iter()
         .map(|entry| {
            let on_event = Arc::clone(self.on_event);
            let (key, value) = (node.key, entry.value.clone());
            Arc::new(move || on_event(PageEvent::Typed(key, value.clone()))) as OnPress
         })
         .collect()
   }

   fn segmented(
      &self,
      node: &PageNode,
      entries: &[SelectEntry],
      selected: Option<&str>,
   ) -> Option<RawDiv> {
      let labels: Vec<&str> = entries.iter().map(|entry| entry.label.as_str()).collect();
      let picked = entries
         .iter()
         .position(|entry| selected == Some(entry.value.as_str()));
      let action = register_modal_action(ModalAction::Select(self.picks(node, entries)));
      let mut control = gpui::hosted::segmented(
         &self.id(node),
         &labels,
         picked,
         &raw const MODAL_SELECT_VTBL,
         action,
      )?;
      let mut row = gpui::h_row(0.0, false)?;
      gpui::push_any(&mut row, &mut control).then_some(row)
   }

   fn select(
      &self,
      node: &PageNode,
      entries: &[SelectEntry],
      selected: Option<&str>,
   ) -> Option<RawDiv> {
      let at = (self.page, node.key);
      let set_open = move |open: bool| {
         let mut selects = OPEN_SELECTS.lock().unwrap_or_else(PoisonError::into_inner);
         if open {
            selects.insert(at);
         } else {
            selects.remove(&at);
         }
         drop(selects);
         force_redraw();
      };
      let options = entries
         .iter()
         .map(|entry| {
            let on_event = Arc::clone(self.on_event);
            let (key, value) = (node.key, entry.value.clone());
            let press: OnPress = Arc::new(move || {
               set_open(false);
               on_event(PageEvent::Typed(key, value.clone()));
            });
            (entry.label.clone(), selected == Some(entry.value.as_str()), press)
         })
         .collect::<Vec<_>>();
      let open = OPEN_SELECTS
         .lock()
         .unwrap_or_else(PoisonError::into_inner)
         .contains(&at);
      let toggle: OnPress = Arc::new(move || set_open(!open));
      let chosen = options
         .iter()
         .find_map(|(label, chosen, _)| chosen.then_some(label.as_str()))
         .unwrap_or_default();
      let mut block = gpui::v_stack(0.0)?;
      gpui::style_div(&mut block, |s| s.length(s.at.size[0], W_FULL));
      let id = self.id(node);
      let select = Select {
         id: &id,
         chosen,
         open,
         checks: false,
         toggle: &toggle,
         options: &options,
      };
      Some(select.push(block))
   }

   fn button(
      &self,
      node: &PageNode,
      label: &str,
      style: ButtonStyle,
      active: bool,
      disabled: bool,
   ) -> Option<RawDiv> {
      let variant = match style {
         ButtonStyle::Danger => BtnVariant::Critical,
         ButtonStyle::Primary => BtnVariant::Primary,
         _ if active => BtnVariant::Primary,
         _ => BtnVariant::Secondary,
      };
      let key = node.key;
      let on_event = Arc::clone(self.on_event);
      let action = ModalAction::PageButton(Arc::new(move || {
         if !disabled {
            on_event(PageEvent::Pressed(key));
         }
      }));
      let wrap = gpui::raw_div()?;
      Some(push_modal_button(wrap, &self.id(node), label, variant, BtnSize::Small, action))
   }

   fn soft_button(
      &self,
      node: &PageNode,
      label: &str,
      icon: Option<&IconSpec>,
      style: ButtonStyle,
      active: bool,
      disabled: bool,
   ) -> Option<RawDiv> {
      let pal = crate::mana_theme::velacord_palette();
      let accent = crate::mana_theme::color_to_hsla(pal.accent, Some(1.0));
      let only_icon = matches!(style, ButtonStyle::Icon);
      let glyph = icon.and_then(crate::icons::path);
      let text_color = match (active, disabled) {
         (_, true) => [0.0, 0.0, 0.6, 0.45],
         (true, false) => argb_to_hsla(col_text()),
         (false, false) => argb_to_hsla(col_muted()),
      };
      let rest = match style {
         ButtonStyle::Pill if active => Some([accent[0], accent[1], accent[2], 0.28]),
         ButtonStyle::Pill => Some([0.0, 0.0, 1.0, 0.06]),
         _ if active => Some([accent[0], accent[1], accent[2], 0.22]),
         _ => None,
      };
      let mut cell = gpui::h_row(6.0, false)?;
      gpui::style_div(&mut cell, |s| {
         s.set(s.at.align_items, ALIGN_CENTER);
         s.float(s.at.flex_shrink, 0.0);
         let (y, x) = if only_icon && glyph.is_some() { (6.0, 6.0) } else { (4.0, 10.0) };
         s.length(s.at.padding[0], gpui_px(y));
         s.length(s.at.padding[2], gpui_px(y));
         s.length(s.at.padding[1], gpui_px(x));
         s.length(s.at.padding[3], gpui_px(x));
         s.lengths(
            &s.at.corner_radii,
            gpui_px(if matches!(style, ButtonStyle::Pill) { 999.0 } else { 8.0 }),
         );
         if let Some(rest) = rest {
            s.solid_background(rest);
         }
      });
      if let Some(path) = glyph
         && let Some(mut svg) = gpui::svg_any(path, gpui_px(16.0), text_color)
      {
         gpui::push_any(&mut cell, &mut svg);
      }
      if !(only_icon && glyph.is_some()) {
         let mut text = gpui::raw_div()?;
         gpui::style_div(&mut text, |s| {
            s.length(s.at.font_size, gpui_px(13.0));
            s.length(s.at.line_height, gpui_px(18.0));
            s.hsla(s.at.text_color, text_color);
            if let Some(field) = s.at.font_weight {
               s.float(field, 550.0);
            }
         });
         let mut words = gpui::str_to_any(label)?;
         gpui::push_any(&mut text, &mut words);
         cell = gpui::push_div(cell, text);
      }
      if disabled {
         return Some(cell);
      }
      gpui::hover_background(&mut cell, &self.id(node), [0.0, 0.0, 1.0, 0.09]);
      let key = node.key;
      let on_event = Arc::clone(self.on_event);
      let action =
         register_modal_action(ModalAction::PageButton(Arc::new(move || {
            on_event(PageEvent::Pressed(key));
         })));
      gpui::pointing(&mut cell);
      listen_mouse_down(&mut cell, (action + 1) as *mut u8, &MODAL_PRESS_VTBL).then_some(cell)
   }

   fn input(
      &self,
      node: &PageNode,
      text: &str,
      placeholder: &str,
      multiline: bool,
   ) -> Option<RawDiv> {
      let on_event = Arc::clone(self.on_event);
      let key = node.key;
      let on_change: Arc<dyn Fn(String) + Send + Sync> =
         Arc::new(move |text| on_event(PageEvent::Typed(key, text)));
      let id = self.id(node);
      let field = PageFieldSpec {
         id: &id,
         initial: text,
         placeholder: gpui::intern_str(placeholder),
         multiline,
         on_change: &on_change,
      };
      let mut element = unsafe { page_field(self.window, self.app, &field) }?;
      let mut wrap = gpui::raw_div()?;
      gpui::style_div(&mut wrap, |s| s.length(s.at.size[0], W_FULL));
      gpui::push_any(&mut wrap, &mut element).then_some(wrap)
   }

   fn text(
      &self,
      node: &PageNode,
      text: &str,
      style: TextStyle,
      color: Option<u32>,
   ) -> Option<RawDiv> {
      let argb = color.map(|rgb| 0xFF00_0000 | rgb);
      let (font_px, argb) = match style {
         TextStyle::Code { highlight } => {
            let id = self.id(node);
            let code = build_code_box(self.msym, &id, text, true, highlight)?;
            let mut outer = gpui::v_stack(0.0)?;
            gpui::style_div(&mut outer, |s| s.length(s.at.size[0], W_FULL));
            return Some(push_code_box(outer, code, &id, self.page, u64::from(node.key)));
         },
         TextStyle::Heading => (17.0, argb),
         TextStyle::Label => (12.0, argb.or_else(|| Some(col_muted()))),
         TextStyle::Muted => (13.5, argb.or_else(|| Some(col_muted()))),
         TextStyle::Body => (13.5, argb),
      };
      let mut block = gpui::v_stack(2.0)?;
      for line in text.lines() {
         let mut div = plain_text_div(line, argb, font_px)?;
         if clock_text(line) {
            gpui::style_div(&mut div, |s| {
               s.shared_string(s.at.font_family, SharedString::from_static(MONO_FONT));
            });
         }
         block = gpui::push_div(block, div);
      }
      Some(block)
   }
}

fn clock_text(text: &str) -> bool {
   let bytes = text.as_bytes();
   matches!(bytes.len(), 5 | 8)
      && bytes.iter().enumerate().all(|(at, byte)| {
         if at % 3 == 2 { *byte == b':' } else { byte.is_ascii_digit() }
      })
}

fn one_line(text: &str, argb: u32, font_px: f32) -> Option<RawDiv> {
   let mut line = plain_text_div(text, Some(argb), font_px)?;
   gpui::style_div(&mut line, |s| {
      s.length(s.at.min_size[0], gpui_px(0.0));
      s.float(s.at.flex_shrink, 1.0);
      s.set(s.at.white_space, WHITE_SPACE_NOWRAP);
      s.set(s.at.overflow_x, OVERFLOW_HIDDEN);
   });
   Some(line)
}

fn list_lead(lead: &Lead) -> Option<RawDiv> {
   const DOT: f32 = 10.0;
   const PICTURE: f32 = 24.0;
   const GLYPH: f32 = 16.0;
   let mut frame = gpui::raw_div()?;
   let round = |div: &mut RawDiv, size: f32, fill: Option<[f32; 4]>| {
      gpui::style_div(div, |s| {
         s.lengths(&s.at.size, gpui_px(size));
         s.lengths(&s.at.corner_radii, gpui_px(size / 2.0));
         s.float(s.at.flex_shrink, 0.0);
         if let Some(fill) = fill {
            s.solid_background(fill);
         }
      });
   };
   match lead {
      Lead::Dot(rgb) => round(&mut frame, DOT, Some(argb_to_hsla(0xFF00_0000 | rgb))),
      Lead::Picture(url) => {
         round(&mut frame, PICTURE, Some([0.0, 0.0, 1.0, 0.06]));
         if let Some(mut image) = gpui::image_any(url, PICTURE, PICTURE, PICTURE / 2.0) {
            gpui::push_any(&mut frame, &mut image);
         }
      },
      Lead::Glyph(icon, color) => {
         let shade = color.map_or_else(col_muted, |rgb| 0xFF00_0000 | rgb);
         let path = crate::icons::path(icon)?;
         let mut svg = gpui::svg_any(path, gpui_px(GLYPH), argb_to_hsla(shade))?;
         round(&mut frame, GLYPH, None);
         gpui::push_any(&mut frame, &mut svg);
      },
   }
   Some(frame)
}

const ROW_MENU_WIDTH: f32 = 208.0;
const ROW_MENU_ROW: f32 = 34.0;
const ROW_MENU_PAD: f32 = 6.0;
const ROW_MENU_EDGE: f32 = 8.0;

fn menu_place(at: [f32; 2], rows: usize, room: [f32; 2]) -> [f32; 2] {
   let rows = f32::from(u16::try_from(rows).unwrap_or(u16::MAX));
   let size = [
      ROW_MENU_WIDTH,
      rows.mul_add(ROW_MENU_ROW, ROW_MENU_PAD * 2.0),
   ];
   std::array::from_fn(|axis| {
      let last = room[axis] - size[axis] - ROW_MENU_EDGE;
      at[axis].min(last).max(ROW_MENU_EDGE)
   })
}

fn row_menu_layer(instance: u64) -> Option<RawDiv> {
   let mut open = row_menu();
   if open.as_ref().is_some_and(|menu| menu.instance != instance) {
      *open = None;
   }
   let menu = open.as_ref()?;
   let [.., wide, tall] = *SCRIM_BOUNDS.lock().unwrap_or_else(PoisonError::into_inner);
   let [left, top] = menu_place(menu.at, menu.row.menu.len(), [wide, tall]);
   let pal = crate::mana_theme::velacord_palette();
   let mut away = gpui::raw_div()?;
   gpui::style_div(&mut away, |s| {
      s.set(s.at.position, POSITION_ABSOLUTE);
      s.lengths(&s.at.inset, gpui_px(0.0));
      s.lengths(&s.at.size, W_FULL);
   });
   block_mouse(&mut away);
   on_mouse_down(&mut away, &ROW_MENU_AWAY_VTBL);
   let mut card = gpui::v_stack(0.0)?;
   gpui::style_div(&mut card, |s| {
      s.set(s.at.position, POSITION_ABSOLUTE);
      s.length(s.at.inset[0], gpui_px(top));
      s.length(s.at.inset[3], gpui_px(left));
      s.length(s.at.size[0], gpui_px(ROW_MENU_WIDTH));
      s.lengths(&s.at.padding, gpui_px(ROW_MENU_PAD));
      s.lengths(&s.at.corner_radii, gpui_px(8.0));
      s.lengths(&s.at.border_widths, gpui_px(1.0));
      s.hsla(s.at.border_color, crate::mana_theme::color_to_hsla(pal.border, Some(0.6)));
      s.solid_background(crate::mana_theme::color_to_hsla(pal.bg_surface, Some(1.0)));
   });
   for (index, choice) in menu.row.menu.iter().enumerate() {
      let shade = if choice.danger { col_error() } else { col_text() };
      let mut line = gpui::h_row(8.0, true)?;
      gpui::style_div(&mut line, |s| {
         s.length(s.at.size[0], W_FULL);
         s.length(s.at.size[1], gpui_px(ROW_MENU_ROW));
         s.pad_xy(8.0, 0.0);
         s.set(s.at.align_items, ALIGN_CENTER);
         s.lengths(&s.at.corner_radii, gpui_px(4.0));
      });
      line = gpui::push_div(line, one_line(&choice.label, shade, 14.0)?);
      if let Some(icon) = &choice.icon
         && let Some(glyph) = list_lead(&Lead::Glyph(
            icon.clone(),
            choice.danger.then(|| col_error() & 0x00FF_FFFF),
         ))
      {
         line = gpui::push_div(line, glyph);
      }
      gpui::hover_background(
         &mut line,
         &format!("velacord-row-menu-{instance}-{index}"),
         crate::mana_theme::color_to_hsla(pal.text, Some(0.08)),
      );
      let (key, on_event) = (menu.row.key, Arc::clone(&menu.row.on_event));
      let action = register_modal_action(ModalAction::PageButton(Arc::new(move || {
         close_row_menu();
         on_event(PageEvent::Typed(key, index.to_string()));
      })));
      gpui::pointing(&mut line);
      listen_mouse_down(&mut line, (action + 1) as *mut u8, &MODAL_PRESS_VTBL);
      card = gpui::push_div(card, line);
   }
   drop(open);
   block_mouse(&mut card);
   swallow_presses(&mut card);
   Some(gpui::push_div(away, card))
}

const fn align_items(align: Align) -> u8 {
   match align {
      Align::Start => 2,
      Align::End => 3,
      Align::Center => ALIGN_CENTER,
      Align::Stretch => 6,
   }
}

struct PageFieldSpec<'a> {
   id:          &'a str,
   initial:     &'a str,
   placeholder: &'static str,
   multiline:   bool,
   on_change:   &'a Arc<dyn Fn(String) + Send + Sync>,
}

fn badge_row(badges: &[(String, Option<u32>)]) -> Option<RawDiv> {
   if badges.is_empty() {
      return None;
   }
   let mut row = gpui::h_row(6.0, false)?;
   gpui::style_div(&mut row, |s| s.set(s.at.flex_wrap, FLEX_WRAP));
   for (text, color) in badges {
      if let Some(mut badge) = gpui::hosted::badge(text, color.map(|rgb| rgb << 8 | 0xFF))
         && gpui::push_any(&mut row, &mut badge)
      {
         continue;
      }
      let argb = color.map(|rgb| 0xFF00_0000 | rgb);
      if let Some(mut pill) = plain_text_div(text, argb, 12.0) {
         let tint = argb_to_hsla(argb.unwrap_or_else(col_muted));
         gpui::style_div(&mut pill, |s| {
            s.solid_background([tint[0], tint[1], tint[2], 0.16]);
            s.lengths(&s.at.corner_radii, gpui_px(6.0));
            s.pad_xy(9.0, 3.0);
         });
         row = gpui::push_div(row, pill);
      }
   }
   Some(row)
}

fn modal_row(row: &ModalRow, id: &str) -> Option<RawDiv> {
   const AVATAR: f32 = 40.0;
   let pal = crate::mana_theme::velacord_palette();
   let mut line = gpui::h_row(12.0, true)?;
   gpui::style_div(&mut line, |s| {
      s.length(s.at.size[0], W_FULL);
      s.pad_xy(12.0, 10.0);
      s.lengths(&s.at.corner_radii, gpui_px(8.0));
      s.lengths(&s.at.border_widths, gpui_px(1.0));
      s.hsla(
         s.at.border_color,
         crate::mana_theme::color_to_hsla(pal.border, Some(0.24)),
      );
      s.solid_background(crate::mana_theme::color_to_hsla(pal.text, Some(0.03)));
   });
   let mut lead = gpui::h_row(12.0, false)?;
   gpui::style_div(&mut lead, |s| {
      s.length(s.at.min_size[0], gpui_px(0.0));
      s.float(s.at.flex_shrink, 1.0);
   });
   if let Some(url) = &row.avatar
      && let Some(mut image) = gpui::image_any(url, AVATAR, AVATAR, AVATAR / 2.0)
   {
      let mut frame = gpui::raw_div()?;
      gpui::style_div(&mut frame, |s| {
         s.lengths(&s.at.size, gpui_px(AVATAR));
         s.lengths(&s.at.corner_radii, gpui_px(AVATAR / 2.0));
         s.float(s.at.flex_shrink, 0.0);
         s.solid_background(crate::mana_theme::color_to_hsla(pal.text, Some(0.06)));
      });
      if gpui::push_any(&mut frame, &mut image) {
         lead = gpui::push_div(lead, frame);
      }
   }
   let mut words = gpui::v_stack(2.0)?;
   gpui::style_div(&mut words, |s| s.length(s.at.min_size[0], gpui_px(0.0)));
   if let Some(title) = plain_text_div(&row.title, None, 14.5) {
      words = gpui::push_div(words, title);
   }
   if let Some(detail) = row
      .detail
      .as_deref()
      .filter(|detail| !detail.is_empty())
      .and_then(|detail| plain_text_div(detail, Some(col_muted()), 12.5))
   {
      words = gpui::push_div(words, detail);
   }
   lead = gpui::push_div(lead, words);
   line = gpui::push_div(line, lead);
   if !row.buttons.is_empty() {
      let mut buttons = gpui::h_row(8.0, false)?;
      gpui::style_div(&mut buttons, |s| s.float(s.at.flex_shrink, 0.0));
      for (at, button) in row.buttons.iter().enumerate() {
         buttons = push_modal_button(
            buttons,
            &format!("{id}-{at}"),
            &button.label,
            if button.danger {
               BtnVariant::Critical
            } else if button.primary {
               BtnVariant::Primary
            } else {
               BtnVariant::Secondary
            },
            BtnSize::Small,
            ModalAction::PageButton(Arc::clone(&button.on_press)),
         );
      }
      line = gpui::push_div(line, buttons);
   }
   Some(line)
}

fn titled_block(gap: f32, label: Option<&str>, description: Option<&str>) -> Option<RawDiv> {
   let mut block = gpui::v_stack(gap)?;
   if let Some(hdr) = label.and_then(|label| plain_text_div(label, None, 14.0)) {
      block = gpui::push_div(block, hdr);
   }
   if let Some(desc) = description.filter(|desc| !desc.is_empty())
      && let Some(line) = plain_text_div(desc, Some(col_muted()), 12.0)
   {
      block = gpui::push_div(block, line);
   }
   Some(block)
}

fn field_block(
   window: *mut c_void,
   app: *mut c_void,
   label: &str,
   description: Option<&str>,
   field: &PageFieldSpec<'_>,
) -> Option<RawDiv> {
   let mut block = titled_block(6.0, Some(label), description)?;
   if let Some(mut element) = unsafe { page_field(window, app, field) } {
      let mut wrap = gpui::raw_div()?;
      gpui::style_div(&mut wrap, |s| s.length(s.at.size[0], W_FULL));
      if gpui::push_any(&mut wrap, &mut element) {
         block = gpui::push_div(block, wrap);
      }
   }
   Some(block)
}

unsafe fn page_field(
   window: *mut c_void,
   app: *mut c_void,
   spec: &PageFieldSpec<'_>,
) -> Option<RawAnyElement> {
   let PageFieldSpec {
      id,
      initial,
      placeholder,
      multiline,
      on_change,
   } = *spec;
   let tf = FIELD_SYM.get()?;
   ensure_page_field(app, window, id, multiline, placeholder)?;

   let (entity, refill) = {
      let mut fields = PAGE_FIELDS.lock().unwrap_or_else(PoisonError::into_inner);
      let field = fields.live.get_mut(id)?;
      let refill = field.refill;
      if refill {
         field.refill = false;
      }
      let entity = field.entity;
      drop(fields);
      (entity, refill)
   };

   let state = unsafe { field_ptr(app, &entity) };
   'sync: {
      if refill {
         unsafe { set_field_text(app, window, &entity, initial) };
         let mut fields = PAGE_FIELDS.lock().unwrap_or_else(PoisonError::into_inner);
         if let Some(field) = fields.live.get_mut(id) {
            field.written = Some(initial.to_owned());
         }
         drop(fields);
         break 'sync;
      }

      if unsafe { field_has_pending(tf, state) } {
         break 'sync;
      }

      let Some(text) = (unsafe { read_field_text(app, &entity) }) else {
         log::warn!("page field {id}: native text read failed");
         break 'sync;
      };

      let mut fields = PAGE_FIELDS.lock().unwrap_or_else(PoisonError::into_inner);
      let Some(field) = fields.live.get_mut(id) else {
         break 'sync;
      };
      let changed = if let Some(written) = field.written.take() {
         let changed = text != written;
         field.seen.clone_from(&text);
         changed
      } else {
         let changed = text != field.seen;
         if changed {
            field.seen.clone_from(&text);
         }
         changed
      };
      drop(fields);

      if changed {
         let on_change = Arc::clone(on_change);
         page_work(move || on_change(text));
      }
   }

   Some(unsafe { field_element(tf, entity, multiline.then_some(SETTING_ROWS), placeholder) })
}

unsafe fn field_element(
   tf: &TextFieldSymbols,
   entity: RawEntity,
   rows: Option<u8>,
   placeholder: &'static str,
) -> RawAnyElement {
   let mut any = MaybeUninit::<RawAnyElement>::uninit();
   if let Some(lines) = rows {
      let mut ta = RawTextArea::zeroed();
      unsafe { (tf.text_area_new)(&raw mut ta, &raw const entity) };
      if let Some(rows) = tf.layout.text_area_rows {
         ta.put(rows, [1u8, lines]);
         ta.put(rows + 2, [1u8, lines]);
      }
      if let Placeholders::Elements { text_area, .. } = tf.layout.placeholders {
         ta.put(text_area, SharedString::from_static(placeholder));
      }
      unsafe { (tf.text_area_into_any)(any.as_mut_ptr(), &raw mut ta) };
   } else {
      let mut ti = RawTextInput::zeroed();
      unsafe { (tf.text_input_new)(&raw mut ti, &raw const entity) };
      if let Placeholders::Elements { text_input, .. } = tf.layout.placeholders {
         ti.put(text_input, SharedString::from_static(placeholder));
      }
      unsafe { (tf.text_input_into_any)(any.as_mut_ptr(), &raw mut ti) };
   }
   unsafe { any.assume_init() }
}

#[expect(
   clippy::too_many_lines,
   reason = "assembles the single active native Mana Modal and scrim overlay"
)]
fn build_overlay(window: *mut c_void, app: *mut c_void) -> Option<RawDiv> {
   let msym = MODAL_SYM.get()?;

   let RenderFrame {
      snapshot: modal_snapshot,
      progress,
      animating,
      interactive,
      instance_id,
   } = active_modal().render_frame(Instant::now())?;
   if animating {
      schedule_next_frame(window, app);
   }

   MODAL_ACTIONS
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clear();
   let append = |div: &mut RawDiv, child: RawDiv| {
      *div = gpui::push_div(std::mem::replace(div, RawDiv::zeroed()), child);
   };
   let footer_button = |id: &str, label: &str, variant: BtnVariant, action: ModalAction| {
      make_modal_button(id, label, variant, BtnSize::Medium, action)
   };

   let (title, subtitle, size_code, body_opt, footer_buttons): (
      String,
      Option<String>,
      u8,
      Option<RawDiv>,
      Vec<RawButton>,
   ) = match modal_snapshot {
      Snapshot::Page(spec) => {
         let body = build_page_body(msym, &spec, instance_id, window, app);
         let buttons = spec.sections.iter().filter_map(|section| {
            match section {
               ModalSection::Footer(buttons) => Some(buttons),
               _ => None,
            }
         });
         let buttons = buttons.flatten().collect::<Vec<_>>();
         let frame = spec.sections.iter().find_map(|section| {
            match section {
               ModalSection::Dialog { subtitle, size } => Some((subtitle.clone(), *size)),
               _ => None,
            }
         });
         let dialog = frame.is_none() && buttons.iter().any(|button| button.primary);
         let side_frame = matches!(frame, Some((_, DialogSize::Side)));
         let close = !dialog && !side_frame && (frame.is_none() || buttons.is_empty());
         let mut footer = Vec::new();
         if dialog {
            footer.extend(footer_button(
               "velacord-modal-close",
               "Cancel",
               BtnVariant::Secondary,
               ModalAction::Close,
            ));
         }
         for (index, button) in buttons.into_iter().enumerate() {
            let variant = if button.danger {
               BtnVariant::Critical
            } else if button.primary {
               BtnVariant::Primary
            } else {
               BtnVariant::Secondary
            };
            footer.extend(footer_button(
               &format!("velacord-page-footer-{index}"),
               &button.label,
               variant,
               ModalAction::PageButton(Arc::clone(&button.on_press)),
            ));
         }
         if close {
            footer.extend(footer_button(
               "velacord-modal-close",
               "Close",
               BtnVariant::Secondary,
               ModalAction::Close,
            ));
         }
         let (subtitle, size) = frame.map_or((None, 3), |(subtitle, size)| {
            let size = match size {
               DialogSize::Small => 1,
               DialogSize::Medium => 2,
               DialogSize::Large => 3,
               DialogSize::Side => SIDE_PANEL,
            };
            (subtitle, size)
         });
         (spec.title, subtitle, size, body, footer)
      },
      Snapshot::Choice(spec) => {
         let dialog = spec
            .sections
            .iter()
            .any(|section| matches!(section, ModalSection::Text { .. }));
         let mut sections = Vec::with_capacity(spec.sections.len());
         let mut footer = Vec::new();
         for section in spec.sections {
            match section {
               ModalSection::Buttons { buttons, .. } if dialog => {
                  for (index, button) in buttons.into_iter().enumerate().rev() {
                     let variant = if button.danger {
                        BtnVariant::Critical
                     } else if index == 0 {
                        BtnVariant::Primary
                     } else {
                        BtnVariant::Secondary
                     };
                     footer.extend(footer_button(
                        &format!("velacord-choice-{index}"),
                        &button.label,
                        variant,
                        ModalAction::PageButton(button.on_press),
                     ));
                  }
               },
               other => sections.push(other),
            }
         }
         let spec = PageModalSpec {
            title: spec.title,
            sections,
         };
         let body = build_page_body(msym, &spec, instance_id, window, app);
         (spec.title, None, if dialog { 2 } else { 1 }, body, footer)
      },
      Snapshot::CodeEditor(ed) => {
         let mut body = gpui::v_stack(10.0);
         if let Some(ref mut b) = body {
            gpui::style_div(b, |s| s.length(s.at.size[0], W_FULL));
            if let Some((msg, color)) = ed.status.line()
               && let Some(st) = plain_text_div(msg, Some(color), 13.0)
            {
               append(b, st);
            }
            if let Some(excerpt) = &ed.excerpt
               && let Some(lines) = numbered_code_box(
                  msym,
                  "velacord-edit-excerpt",
                  excerpt.first,
                  &CodeLines::of(&excerpt.text),
                  excerpt.caret,
               )
            {
               append(b, lines);
            }
            if let Some(code) = &ed.preview {
               if let Some(view) = numbered_code_box(msym, "velacord-edit-preview", 1, code, None) {
                  append(b, view);
               }
            } else if let Some(tf) = FIELD_SYM.get()
               && let Some(ent) =
                  unsafe { ensure_field_entity(app, window, FieldSlot::Code, CODE_PLACEHOLDER) }
            {
               if let Some(init) = &ed.pending_init {
                  unsafe { set_field_text(app, window, &ent, init) };
               }
               let mut ta_any =
                  unsafe { field_element(tf, ent, Some(EDITOR_ROWS), CODE_PLACEHOLDER) };
               if let Some(mut wrap) = gpui::v_stack(4.0) {
                  gpui::style_div(&mut wrap, |s| {
                     s.length(s.at.size[0], W_FULL);
                     s.shared_string(s.at.font_family, SharedString::from_static(MONO_FONT));
                     s.length(s.at.font_size, gpui_px(12.5));
                  });
                  if gpui::push_any(&mut wrap, &mut ta_any) {
                     append(b, wrap);
                  }
               }
            } else if let Some(msg) = plain_text_div(
               "Native TextArea could not be resolved on this Discord build.",
               Some(col_error()),
               13.5,
            ) {
               append(b, msg);
            }
         }
         let preview = if ed.preview.is_some() {
            "Edit"
         } else {
            "Preview"
         };
         let footer = [
            footer_button(
               "velacord-edit-cancel",
               "Cancel",
               BtnVariant::Secondary,
               ModalAction::Close,
            ),
            footer_button(
               "velacord-edit-copy",
               "Copy Source",
               BtnVariant::Secondary,
               ModalAction::CopyCode,
            ),
            footer_button(
               "velacord-edit-preview",
               preview,
               BtnVariant::Secondary,
               ModalAction::TogglePreview,
            ),
            footer_button(
               "velacord-edit-save",
               "Save & Reload",
               BtnVariant::Primary,
               ModalAction::SaveCode(ed.plugin.clone()),
            ),
         ];
         (
            format!("Edit Plugin · {}", ed.plugin),
            None,
            3,
            body,
            footer.into_iter().flatten().collect(),
         )
      },
      Snapshot::InstallUrl(inst) => {
         let mut body = gpui::v_stack(10.0);
         if let Some(ref mut b) = body {
            gpui::style_div(b, |s| s.length(s.at.size[0], W_FULL));
            let placeholder = match &inst.target {
               FieldTarget::Install => "https://example.com/plugin.js",
               FieldTarget::Setting(_) => "Leave empty to clear",
               FieldTarget::Prompt(_) => "",
            };
            if let Some(tf) = FIELD_SYM.get()
               && let Some(ent) =
                  unsafe { ensure_field_entity(app, window, FieldSlot::Url, placeholder) }
            {
               if let Some(init) = &inst.pending_init {
                  unsafe { set_field_text(app, window, &ent, init) };
               }
               let mut ti_any = unsafe { field_element(tf, ent, None, placeholder) };
               if let Some(mut wrap) = gpui::v_stack(4.0) {
                  gpui::style_div(&mut wrap, |s| s.length(s.at.size[0], W_FULL));
                  if gpui::push_any(&mut wrap, &mut ti_any) {
                     append(b, wrap);
                  }
               }
            } else if let Some(msg) = plain_text_div(
               "Native TextInput could not be resolved on this Discord build.",
               Some(col_error()),
               13.5,
            ) {
               append(b, msg);
            }
            if let Some((msg, color)) = inst.status.line()
               && let Some(st) = plain_text_div(msg, Some(color), 13.0)
            {
               append(b, st);
            }
         }
         let mut footer = Vec::from_iter(footer_button(
            "velacord-url-cancel",
            "Cancel",
            BtnVariant::Secondary,
            ModalAction::Close,
         ));
         if !matches!(inst.status, FieldStatus::Working(_)) {
            let submit = match inst.target {
               FieldTarget::Install => "Install Plugin",
               FieldTarget::Setting(_) => "Save",
               FieldTarget::Prompt(_) => "Send",
            };
            footer.extend(footer_button(
               "velacord-url-install",
               submit,
               BtnVariant::Primary,
               ModalAction::SubmitInstallUrl,
            ));
         }
         let (title, subtitle) = match &inst.target {
            FieldTarget::Setting(field) => (field.title.clone(), Some(field.plugin.clone())),
            FieldTarget::Prompt(prompt) => (prompt.title.clone(), None),
            FieldTarget::Install => {
               (
                  "Install Plugin from URL".to_owned(),
                  Some(
                     "Paste an https:// URL pointing to a Velacord .js or .wasm plugin.".to_owned(),
                  ),
               )
            },
         };
         (title, subtitle, 2, body, footer)
      },
   };

   let mut body_div = body_opt?;
   let close_rc = gpui::alloc_rc_u64(0)?;

   let at = &msym.layout;
   let title_ss = SharedString::from_str(&title);
   let mut m = RawModal::zeroed();
   unsafe { (msym.modal_new)(&raw mut m, &raw const title_ss) };
   let side = size_code == SIDE_PANEL;
   m.put(at.scale, if side { 2 } else { size_code });
   if let Some(sub) = subtitle {
      m.put(at.subtitle, SharedString::from_str(&sub));
   }
   m.put(at.on_close, close_rc);
   m.put(at.on_close + 8, &raw const MODAL_CLOSE_VTBL);
   let modal_any = unsafe {
      let mut next = RawModal::zeroed();
      (msym.modal_child_div)(&raw mut next, &raw mut m, &raw mut body_div);
      let mut m = next;

      for mut btn in footer_buttons {
         let mut next = RawModal::zeroed();
         (msym.modal_footer_button)(&raw mut next, &raw mut m, &raw mut btn);
         m = next;
      }

      let mut any = MaybeUninit::<RawAnyElement>::uninit();
      (msym.modal_into_any)(any.as_mut_ptr(), &raw mut m);
      any.assume_init()
   };

   let alpha = progress.clamp(0.0, 1.0);
   let mut scrim = gpui::raw_div()?;
   gpui::style_div(&mut scrim, |s| {
      s.set(s.at.position, POSITION_ABSOLUTE);
      s.lengths(&s.at.inset, gpui_px(0.0));
      s.lengths(&s.at.size, W_FULL);
      s.set(s.at.display, DISPLAY_FLEX);
      if side {
         s.set(s.at.align_items, ALIGN_STRETCH);
         s.set(s.at.justify_content, JUSTIFY_END);
         s.lengths(&s.at.padding, gpui_px(12.0));
         s.solid_background([0.0, 0.0, 0.0, 0.18 * alpha]);
      } else {
         s.set(s.at.align_items, ALIGN_CENTER);
         s.set(s.at.justify_content, ALIGN_CENTER);
         s.solid_background([0.0, 0.0, 0.0, 0.68 * alpha]);
      }
   });
   let mut card = div_with_id(
      msym,
      gpui::raw_div()?,
      &format!("velacord-window-{instance_id}"),
   );
   let mut wrapped = match wrap_scale_fade(modal_any, progress, instance_id) {
      Ok(scaled) => {
         gpui::style_div(&mut card, |s| s.set(s.at.display, DISPLAY_FLEX));
         scaled
      },
      Err(raw) => {
         gpui::style_div(&mut card, |s| {
            s.set(s.at.display, DISPLAY_FLEX);
            if alpha < 1.0 {
               s.float(s.at.opacity, alpha);
            }
         });
         raw
      },
   };
   if !gpui::push_any(&mut card, &mut wrapped) {
      return None;
   }
   if interactive {
      block_mouse(&mut scrim);
      on_mouse_down(&mut scrim, &SCRIM_PRESS_VTBL);
      on_mouse_down(&mut card, &CARD_PRESS_VTBL);
   }
   scrim = gpui::push_div(scrim, card);
   if interactive && let Some(menu) = row_menu_layer(instance_id) {
      scrim = gpui::push_div(scrim, menu);
   }
   Some(scrim)
}

#[cfg(test)]
mod tests {
   #[test]
   fn only_fields_of_replaced_parts_are_used_again() {
      use std::collections::HashSet;

      use phoenix_runtime::{
         PageKind,
         PageNode,
      };

      use super::{
         left_page,
         node_keys,
      };

      let node = |key, children| {
         PageNode {
            key,
            kind: PageKind::Divider,
            children,
         }
      };
      let mut keys = HashSet::new();
      node_keys(&node(1, vec![node(2, vec![node(12, vec![])])]), &mut keys);
      let page = "velacord-tree-7-";
      assert!(!left_page("velacord-tree-7-12", page, &keys));
      assert!(left_page("velacord-tree-7-3", page, &keys));
      assert!(left_page("velacord-tree-7-12", page, &HashSet::new()));
      assert!(!left_page("velacord-tree-71-3", page, &keys));
      assert!(!left_page("theme-studio-color", page, &keys));
   }

   #[test]
   fn every_new_window_starts_fresh() {
      let page = |id| {
         super::ActiveModal::Page {
            id,
            spec: super::PageModalSpec {
               title:    String::new(),
               sections: Vec::new(),
            },
         }
      };
      let now = std::time::Instant::now();
      let mut state = super::ModalState::empty();
      state.open(page(1), now);
      let first = state.render_frame(now).unwrap().instance_id;
      assert_eq!(state.render_frame(now).unwrap().instance_id, first);
      state.open(page(2), now);
      let second = state.render_frame(now).unwrap().instance_id;
      assert_ne!(first, second);
      state.close(now);
      state.open(page(3), now);
      assert_ne!(second, state.render_frame(now).unwrap().instance_id);
   }

   #[test]
   fn coalesce_folds_whitespace_and_same_colors() {
      let tokens = [
         (1, "  "),
         (2, "\"k\""),
         (3, ":"),
         (1, " "),
         (4, "1"),
         (4, "2"),
         (3, ","),
      ];
      assert_eq!(super::coalesce(tokens.into_iter()), vec![
         (2, "  \"k\"".to_owned()),
         (3, ": ".to_owned()),
         (4, "12".to_owned()),
         (3, ",".to_owned()),
      ]);
   }

   const CODE: &str = "// @name p\n\"use strict\";\nconst a = 1;\nconst b = ;\nphoenix.log(a);\n\n";

   #[test]
   fn an_excerpt_holds_the_lines_around_the_error() {
      let excerpt = super::Excerpt::of(CODE, super::At::Line {
         line:   4,
         column: 11,
      })
      .unwrap();
      assert_eq!(excerpt.first, 2);
      assert_eq!(
         excerpt.text,
         "\"use strict\";\nconst a = 1;\nconst b = ;\nphoenix.log(a);\n"
      );
      assert_eq!(excerpt.caret, Some((4, 11)));
      let top = super::Excerpt::of(CODE, super::At::Line {
         line:   1,
         column: 1,
      })
      .unwrap();
      assert_eq!((top.first, top.text.lines().count()), (1, 3));
   }

   #[test]
   fn an_excerpt_at_the_end_shows_the_last_code() {
      let excerpt = super::Excerpt::of(CODE, super::At::End).unwrap();
      assert_eq!(excerpt.first, 3);
      assert_eq!(excerpt.text, "const a = 1;\nconst b = ;\nphoenix.log(a);");
      assert_eq!(excerpt.caret, None);
      assert_eq!(super::Excerpt::of(CODE, super::At::Nowhere), None);
   }

   #[test]
   fn code_lines_keep_a_comment_across_lines() {
      use phoenix_runtime::highlight::Kind::{
         Comment,
         Plain,
      };
      let code = super::CodeLines::of("a /* x\ny */ b\r\n\tc");
      assert_eq!(code.tokens, vec![
         vec![(Plain, "a ".to_owned()), (Comment, "/* x".to_owned())],
         vec![(Comment, "y */".to_owned()), (Plain, " b".to_owned())],
         vec![(Plain, "    c".to_owned())],
      ]);
      assert_eq!(code.text, ["a /* x", "y */ b", "\tc"]);
   }

   #[test]
   fn a_window_stays_as_it_is_without_the_deferred_element() {
      let child = super::RawAnyElement([7; phoenix_sigs::layout::ANY_ELEMENT]);
      assert_eq!(super::raised(child).0, [7; phoenix_sigs::layout::ANY_ELEMENT]);
   }

   #[test]
   fn a_row_menu_stays_inside_the_window() {
      use super::{ROW_MENU_EDGE, ROW_MENU_ROW, ROW_MENU_WIDTH, menu_place};
      let room = [960.0, 560.0];
      assert_eq!(menu_place([300.0, 200.0], 3, room), [300.0, 200.0]);
      let [left, top] = menu_place([950.0, 555.0], 3, room);
      assert!(left + ROW_MENU_WIDTH < room[0] && top + 3.0 * ROW_MENU_ROW < room[1]);
      assert_eq!(menu_place([10.0, 10.0], 3, [0.0, 0.0]), [ROW_MENU_EDGE; 2]);
   }

   #[test]
   fn the_caret_counts_tabs_as_drawn() {
      assert_eq!(super::caret_indent("\tconst b = ;", 12), 14);
      assert_eq!(super::caret_indent("x", 1), 0);
   }
}
