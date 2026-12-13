mod aids;
pub mod double_tap;
pub mod banners;
pub mod commands;
mod emoji;
pub mod events;
pub mod hidden;
pub mod menu;
pub mod mentions;
pub mod mount;
pub mod nodes;
pub mod pages;
mod profile;
pub mod props;
mod sink;
mod slots;
mod tabs;
pub mod targets;
pub mod tree;
mod tints;
pub mod wasm;
mod worker;

use std::{
   collections::{
      HashMap,
      HashSet,
      VecDeque,
   },
   fmt,
   sync::{
      LazyLock,
      Mutex,
      MutexGuard,
      PoisonError,
      atomic::{
         AtomicBool,
         AtomicI32,
         AtomicU64,
         Ordering,
      },
   },
   thread,
   time::Instant,
};

use phoenix_runtime::PageNode;
use phoenix_ui_mobile::{
   Node,
   Op,
   Prop,
   Props,
   ViewKind,
   encode,
   inspect::TreeJson,
   mirror::Mirror,
   set_prop,
};
use phoenix_wire::{
   Key,
   Value,
};

use crate::{
   bridge,
   patches::{
      banners::{
         BannerAction,
         BannerQueue,
      },
      commands::Command,
      nodes::NodeMatch,
      props::PatchTarget,
      sink::PatchSink,
      targets::{
         Seen,
         Target,
         Templates,
      },
      worker::{
         Job,
         WORKER_THREAD,
         queue,
         run,
         take_jobs,
      },
   },
};

const FIRST_ID: i32 = 0x5800_0000;
const FORCE_VALUE: Prop = Prop::named("forceValue");
const RESULTS_CAP: usize = 4096;
const PAGE: Prop = Prop::named("page");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ContributionId(u64);

impl ContributionId {
   pub fn next() -> Self {
      static NEXT: AtomicU64 = AtomicU64::new(1);
      Self(NEXT.fetch_add(1, Ordering::Relaxed))
   }
}

impl fmt::Display for ContributionId {
   fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
      self.0.fmt(formatter)
   }
}

pub struct Contribution {
   pub id:          ContributionId,
   pub plugin:      String,
   pub target:      Target,
   pub label:       String,
   pub icon:        Option<String>,
   pub tint:        Option<i64>,
   pub danger:      bool,
   pub priority:    i32,
   pub conditional: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Place {
   Screen,
   Message(String),
   MessageNear {
      anchor: String,
      offset: i32,
   },
   User(Option<String>),
   Channel(String),
}

#[derive(Clone)]
pub struct Rendered {
   pub text:  String,
   pub color: Option<i64>,
   pub tint:  Option<i64>,
   pub icons: Vec<String>,
}

#[derive(Clone)]
pub enum Outcome {
   Text(Option<Rendered>),
   Shown(bool),
   Page(Vec<Block>),
   Tree {
      page: u32,
      root: PageNode,
   },
}

#[derive(Clone)]
pub enum Block {
   Text {
      title: Option<String>,
      text:  String,
      color: Option<i64>,
   },
   Entry {
      avatar:   Option<String>,
      title:    String,
      subtitle: Option<String>,
      text:     String,
      badges:   Vec<String>,
      images:   Vec<String>,
      actions:  Vec<BlockAction>,
      side:     Vec<BlockAction>,
      hold:     Option<u32>,
   },
   Buttons(Vec<BlockAction>),
   Input {
      placeholder: String,
      handler:     u32,
      send:        bool,
   },
   Button {
      label:   String,
      danger:  bool,
      handler: u32,
   },
}

#[derive(Clone)]
pub struct BlockAction {
   pub label:   String,
   pub danger:  bool,
   pub color:   Option<i64>,
   pub handler: Option<u32>,
}

pub enum Sent {
   Cancel,
   Text(String),
   Unchanged,
}

struct PropPatch {
   id:       u64,
   plugin:   String,
   matcher:  NodeMatch,
   target:   PatchTarget,
   props:    Props,
   add_on:   Vec<String>,
   once:     bool,
   deadline: Option<Instant>,
}

struct EventHookMeta {
   id:        u64,
   plugin:    String,
   event:     Key,
   intercept: bool,
}

struct NodeWatcher {
   id:      u64,
   plugin:  String,
   matcher: NodeMatch,
}

#[derive(Default)]
pub struct UiContext {
   pub channel_id:      Option<String>,
   pub message_id:      Option<String>,
   pub user_id:         Option<String>,
   pub current_user_id: Option<String>,
   pub message:         Option<String>,
}

#[derive(Clone)]
enum Handler {
   Press {
      contribution: ContributionId,
      place:        Place,
      dismiss:      bool,
   },
   Pick(String),
   Tab { contribution: ContributionId },
   Block {
      contribution: ContributionId,
      index:        u32,
   },
   Input {
      contribution: ContributionId,
      index:        u32,
   },
   Page { contribution: ContributionId },
   Send {
      contribution: ContributionId,
      index:        u32,
   },
   Choice { menu: u32, index: i32 },
   Hold {
      contribution: ContributionId,
      index:        u32,
   },
   PageBack(u32),
   PageButton { page: u32, index: u32 },
   Tree {
      page:   u32,
      key:    u32,
      toggle: Option<bool>,
   },
   TreeInput { page: u32, key: u32 },
   TreePick {
      page:  u32,
      key:   u32,
      value: String,
   },
   BannerPress(u32),
   BannerDismiss(u32),
   Mounted {
      mount:   u32,
      press:   Option<u32>,
      dismiss: Option<u32>,
   },
}

pub struct Draft {
   kind:  ViewKind,
   props: Props,
   kids:  Vec<Self>,
   press: Option<Handler>,
   src:   Option<u32>,
}

impl Draft {
   fn from_node(node: &Node) -> Self {
      Self {
         kind:  node.kind.clone(),
         props: node
            .props
            .iter()
            .filter(|(_, value)| !matches!(value, Value::WPatch { .. }))
            .cloned()
            .collect(),
         kids:  node.kids.iter().map(Self::from_node).collect(),
         press: None,
         src:   node.src,
      }
   }

   fn find(&mut self, src: u32) -> Option<&mut Self> {
      if self.src == Some(src) {
         return Some(self);
      }
      self.kids.iter_mut().find_map(|kid| kid.find(src))
   }

   fn set(&mut self, key: Prop, value: Option<Value>) {
      set_prop(&mut self.props, key, value);
   }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SlotKind {
   Target(Target),
   Suggestions,
   Menu(u32),
   Page(u32),
   Banner(u32),
   Mounted(u32),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Before {
   Start,
   Node(i32),
   End,
}

struct Slot {
   kind:   SlotKind,
   anchor: i32,
   parent: i32,
   before: Before,
   place:  Place,
   roots:  Vec<i32>,
   all:    Vec<i32>,
}

#[derive(Default)]
struct Patches {
   mirror:         Mirror,
   templates:      Templates,
   seen:           Seen,
   contributions:  Vec<Contribution>,
   commands:       Vec<Command>,
   interceptors:   usize,
   pickers:        usize,
   sticker_picks:  usize,
   wasm_emoji:     bool,
   wasm_stickers:  bool,
   event_hooks:    Vec<EventHookMeta>,
   node_watchers:  Vec<NodeWatcher>,
   prop_rules:     Vec<PropPatch>,
   patched_lists:  HashMap<i32, HashSet<u64>>,
   slots:          Vec<Slot>,
   anchors:        HashMap<Target, HashSet<i32>>,
   handlers:       HashMap<i32, Handler>,
   results:        HashMap<(ContributionId, Place), Outcome>,
   pending:        HashSet<(ContributionId, Place)>,
   next_id:        i32,
   channel:        Option<String>,
   suggestions:    commands::Suggestions,
   resent:         Vec<Vec<u8>>,
   users:          HashMap<Place, Option<String>>,
   grown:          HashSet<i32>,
   late:           Vec<Op>,
   tints:          HashMap<String, i64>,
   texts:          HashMap<i32, (String, Props)>,
   shown:          HashMap<i32, ContributionId>,
   rust_heights:   HashMap<i32, Value>,
   page_heights:   HashMap<(i32, ContributionId), f64>,
   typed:          HashMap<(ContributionId, Place, u32), String>,
   tab_parts:      HashMap<i32, (i32, i32)>,
   menus:          HashMap<u32, menu::Answer>,
   static_tabs:    HashSet<i32>,
   hidden:         HashMap<String, usize>,
   hidden_entries: Vec<(u64, String, String)>,
   hidden_nodes:   HashSet<i32>,
   banner_queue:   BannerQueue,
   banner_actions: HashMap<u32, BannerAction>,
   trees:          HashMap<u32, pages::Shown>,
}

static ROOT_ID: AtomicI32 = AtomicI32::new(0);

static PATCHES: LazyLock<Mutex<Patches>> = LazyLock::new(|| {
   Mutex::new(Patches {
      next_id: FIRST_ID,
      ..Patches::default()
   })
});
static ACTIVE: AtomicBool = AtomicBool::new(false);
static ORIGINALS: Mutex<VecDeque<(String, String)>> = Mutex::new(VecDeque::new());
static GUARDING: AtomicBool = AtomicBool::new(false);
const ORIGINALS_CAP: usize = 256;

pub fn remember_original(shown: String, original: String) {
   let mut originals = ORIGINALS.lock().unwrap_or_else(PoisonError::into_inner);
   originals.retain(|(known, _)| *known != shown);
   if originals.len() == ORIGINALS_CAP {
      originals.pop_front();
   }
   originals.push_back((shown, original));
   drop(originals);
   GUARDING.store(true, Ordering::Release);
}

fn patches() -> MutexGuard<'static, Patches> {
   PATCHES.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn here() -> phoenix_runtime::Here {
   let context = worker::press_context(&Place::Screen);
   phoenix_runtime::Here {
      channel: context.channel_id,
      guild:   None,
      me:      context.current_user_id,
   }
}

pub fn start() {
   let Some(receiver) = take_jobs() else {
      log::warn!("patches: already started");
      return;
   };
   emoji::install();
   bridge::install(Box::new(PatchSink));
   #[cfg(target_os = "android")]
   bridge::jni::attach();
   let spawned = thread::Builder::new()
      .name(WORKER_THREAD.to_owned())
      .spawn(move || {
         for job in receiver {
            let ops = run(job);
            if !ops.is_empty() && !bridge::apply_ops(&encode(&ops)) {
               log::warn!("patches: the UI update did not apply");
            }
         }
      });
   if let Err(err) = spawned {
      log::warn!("patches: no worker thread: {err}");
   }
}

pub fn add(contribution: Contribution) {
   ACTIVE.store(true, Ordering::Release);
   let target = contribution.target;
   let mut state = patches();
   state.contributions.push(contribution);
   state
      .contributions
      .sort_by_key(|contribution| std::cmp::Reverse(contribution.priority));
   drop(state);
   queue(Job::Refresh(target));
}

pub fn remove(id: ContributionId) {
   let mut state = patches();
   let Some(at) = state
      .contributions
      .iter()
      .position(|contribution| contribution.id == id)
   else {
      return;
   };
   let target = state.contributions.remove(at).target;
   state
      .results
      .retain(|(contribution, _), _| *contribution != id);
   drop(state);
   queue(Job::Refresh(target));
}

pub fn update(id: ContributionId, place: Option<Place>) {
   let mut state = patches();
   if let Some(place) = place {
      if state.pending.insert((id, place.clone())) {
         queue(Job::Evaluate(id, place));
      }
      return;
   }
   let Some(target) = state
      .contributions
      .iter()
      .find(|contribution| contribution.id == id)
      .map(|contribution| contribution.target)
   else {
      return;
   };
   state
      .results
      .retain(|(contribution, _), _| *contribution != id);
   drop(state);
   queue(Job::Refresh(target));
}

pub fn update_user(id: ContributionId, user: &str) {
   let mut state = patches();
   let Some(target) = state
      .contributions
      .iter()
      .find(|contribution| contribution.id == id)
      .map(|contribution| contribution.target)
   else {
      return;
   };
   let Patches {
      slots,
      users,
      results,
      pending,
      ..
   } = &mut *state;
   let about = |place: &Place| {
      match place {
         Place::User(known) => known.as_deref() == Some(user),
         _ => {
            users
               .get(place)
               .is_some_and(|known| known.as_deref() == Some(user))
         },
      }
   };
   let shown = slots
      .iter()
      .filter(|slot| slot.kind == SlotKind::Target(target) && about(&slot.place))
      .map(|slot| slot.place.clone())
      .collect::<HashSet<_>>();
   results.retain(|(contribution, place), _| {
      *contribution != id || shown.contains(place) || !about(place)
   });
   let asked = shown
      .into_iter()
      .filter(|place| pending.insert((id, place.clone())))
      .collect::<Vec<_>>();
   drop(state);
   for place in asked {
      queue(Job::Evaluate(id, place));
   }
}

#[derive(Clone, Copy)]
pub enum TintChange {
   Keep,
   Clear,
   Set(i64),
}

pub fn update_button(
   id: ContributionId,
   icon: Option<String>,
   label: Option<String>,
   tint: TintChange,
) {
   let mut state = patches();
   let Some(contribution) = state.contributions.iter_mut().find(|known| known.id == id) else {
      return;
   };
   if let Some(icon) = icon {
      contribution.icon = Some(icon);
   }
   if let Some(label) = label {
      contribution.label = label;
   }
   match tint {
      TintChange::Keep => {},
      TintChange::Clear => contribution.tint = None,
      TintChange::Set(color) => contribution.tint = Some(color),
   }
   let target = contribution.target;
   drop(state);
   queue(Job::Refresh(target));
}

pub fn root_id() -> Option<i32> {
   patches().mirror.root()
}

pub fn with_tree<R>(
   root: Option<i32>,
   depth: usize,
   with: impl FnOnce(Option<TreeJson<'_>>) -> R,
) -> R {
   let state = patches();
   let id = root.or_else(|| state.mirror.root());
   with(id.map(|id| TreeJson::new(&state.mirror, id, depth)))
}

pub fn evaluated(contribution: ContributionId, place: Place, outcome: Outcome) {
   queue(Job::Evaluated(contribution, place, outcome));
}

pub fn set_interceptors(count: usize) {
   if count > 0 {
      ACTIVE.store(true, Ordering::Release);
   }
   patches().interceptors = count;
}

pub fn set_emoji_pickers(count: usize) {
   if count > 0 {
      ACTIVE.store(true, Ordering::Release);
   }
   let mut state = patches();
   state.pickers = count;
   let unlocked = state.takes_emoji();
   drop(state);
   emoji::unlock(unlocked);
}

pub fn set_sticker_pickers(count: usize) {
   if count > 0 {
      ACTIVE.store(true, Ordering::Release);
   }
   patches().sticker_picks = count;
}

pub fn set_wasm_picker(picker: phoenix_runtime::Picker, on: bool) {
   if on {
      ACTIVE.store(true, Ordering::Release);
   }
   let mut state = patches();
   match picker {
      phoenix_runtime::Picker::Emoji => state.wasm_emoji = on,
      phoenix_runtime::Picker::Sticker => state.wasm_stickers = on,
   }
   let unlocked = state.takes_emoji();
   drop(state);
   emoji::unlock(unlocked);
}

impl Patches {
   const fn takes_emoji(&self) -> bool {
      self.pickers > 0 || self.wasm_emoji
   }

   const fn takes_stickers(&self) -> bool {
      self.sticker_picks > 0 || self.wasm_stickers
   }
}

pub fn forget(plugin: &str) {
   let mut state = patches();
   let targets = state
      .contributions
      .iter()
      .filter(|contribution| contribution.plugin == plugin)
      .map(|contribution| contribution.target)
      .collect::<HashSet<_>>();
   let gone = state
      .contributions
      .iter()
      .filter(|contribution| contribution.plugin == plugin)
      .map(|contribution| contribution.id)
      .collect::<HashSet<_>>();
   state
      .contributions
      .retain(|contribution| contribution.plugin != plugin);
   state
      .results
      .retain(|(contribution, _), _| !gone.contains(contribution));
   let had_commands = state
      .commands
      .iter()
      .any(|command| command.plugin == plugin);
   state.commands.retain(|command| command.plugin != plugin);
   let mut unhidden = Vec::new();
   state.hidden_entries.retain(|(_, owner, aid)| {
      if owner == plugin {
         unhidden.push(aid.clone());
         false
      } else {
         true
      }
   });
   for aid in &unhidden {
      if let Some(count) = state.hidden.get_mut(aid) {
         *count = count.saturating_sub(1);
         if *count == 0 {
            state.hidden.remove(aid);
         }
      }
   }
   state.event_hooks.retain(|hook| hook.plugin != plugin);
   state
      .node_watchers
      .retain(|watcher| watcher.plugin != plugin);
   let had_list_patches = state
      .prop_rules
      .iter()
      .any(|patch| patch.plugin == plugin && patch.target == PatchTarget::List);
   state.prop_rules.retain(|patch| patch.plugin != plugin);
   drop(state);
   if !unhidden.is_empty() {
      queue(Job::RefreshHidden);
   }
   for target in targets {
      queue(Job::Refresh(target));
   }
   if had_commands {
      queue(Job::Suggest);
   }
   if had_list_patches {
      queue(Job::RefreshPropPatches);
   }
}

const HIDDEN: Prop = Prop::named("hidden");

fn number(value: &Value) -> Option<f64> {
   match value {
      Value::F64(number) => Some(*number),
      Value::I32(number) => Some(f64::from(*number)),
      _ => None,
   }
}

const BACKGROUND: Prop = Prop::named("background");
