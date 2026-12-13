use std::sync::{
   LazyLock,
   Mutex,
   PoisonError,
   mpsc::{
      self,
      Receiver,
      Sender,
   },
};

use phoenix_runtime::{
   PageEvent,
   js::Engine,
   store,
};
use phoenix_ui_mobile::{
   Op,
   Props,
};
use phoenix_wire::{
   Key,
   Value,
};
use serde::Deserialize;

use crate::{
   bridge,
   js::{
      mount::mount_callback,
      page::page_press,
      ui::{
         ui_evaluate,
         ui_press,
      },
      view,
   },
   patches::{
      ContributionId,
      Draft,
      Outcome,
      Patches,
      Place,
      RESULTS_CAP,
      UiContext,
      aids::message_id,
      banners,
      banners::BannerSpec,
      double_tap,
      commands,
      emoji,
      menu::{
         Answer,
         MenuItem,
         SheetBody,
      },
      mount,
      mount::{
         MountBefore,
         MountNode,
      },
      nodes::NodeInfo,
      pages,
      pages::PageSection,
      patches,
      profile,
      targets::Target,
      tree,
      wasm,
   },
};

pub enum Job {
   Refresh(Target),
   Evaluate(ContributionId, Place),
   Evaluated(ContributionId, Place, Outcome),
   Press(ContributionId, Place),
   Suggest,
   Pick {
      input: i32,
      name:  String,
   },
   Submit {
      input: i32,
      text:  String,
      frame: Vec<u8>,
   },
   InsertComposer {
      text:   String,
      answer: mpsc::SyncSender<bool>,
   },
   Select {
      pager:        i32,
      contribution: ContributionId,
   },
   Leave {
      pager: i32,
      index: i32,
   },
   Block {
      contribution: ContributionId,
      place:        Place,
      index:        u32,
      text:         Option<String>,
      input:        Option<i32>,
   },
   PageHeight {
      pager:        i32,
      contribution: ContributionId,
      height:       f64,
   },
   Send {
      contribution: ContributionId,
      place:        Place,
      index:        u32,
   },
   Menu {
      title:  Option<String>,
      body:   Option<SheetBody>,
      items:  Vec<MenuItem>,
      answer: Answer,
   },
   ActionChild {
      action:  u64,
      child:   u32,
      message: String,
   },
   CloseMenu {
      menu:  u32,
      index: i32,
   },
   OpenPage {
      id:       u32,
      title:    String,
      sections: Vec<PageSection>,
   },
   OpenTree {
      id:    u32,
      title: String,
      root:  Draft,
   },
   ReplaceTree {
      id:   u32,
      root: Draft,
   },
   TreeEvent {
      page:  u32,
      event: PageEvent,
   },
   ClosePage(u32),
   PagePress {
      page:  u32,
      index: u32,
   },
   RefreshHidden,
   Emoji {
      input: i32,
      id:    String,
      frame: Vec<u8>,
   },
   Sticker {
      id:    String,
      frame: Vec<u8>,
   },
   RefreshPropPatches,
   UpdateNode {
      node:  i32,
      props: Props,
   },
   ViewEvent {
      node:       i32,
      event:      Key,
      payload:    Value,
      aid:        Option<String>,
      message_id: Option<String>,
      frame:      Option<Vec<u8>>,
   },
   NodeCreated {
      watchers: Vec<u64>,
      info:     NodeInfo,
   },
   ShowBanner(BannerSpec),
   FlushBanners,
   DismissBanner(u32),
   BannerPressed(u32),
   Mount {
      id:     u32,
      parent: Option<i32>,
      before: MountBefore,
      node:   MountNode,
   },
   Unmount(u32),
   MountCallback {
      mount:    u32,
      callback: u32,
   },
}

static WORKER: LazyLock<Worker> = LazyLock::new(|| {
   let (sender, receiver) = mpsc::channel();
   Worker {
      sender,
      receiver: Mutex::new(Some(receiver)),
   }
});

struct Worker {
   sender:   Sender<Job>,
   receiver: Mutex<Option<Receiver<Job>>>,
}

pub const WORKER_THREAD: &str = "phoenix-patches";

pub fn take_jobs() -> Option<Receiver<Job>> {
   WORKER
      .receiver
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .take()
}

pub fn queue(job: Job) {
   if WORKER.sender.send(job).is_err() {
      log::warn!("patches: the worker is gone");
   }
}

pub fn run(job: Job) -> Vec<Op> {
   match job {
      Job::Refresh(target) => patches().redraw(target),
      Job::Select {
         pager,
         contribution,
      } => patches().select_tab(pager, contribution),
      Job::Leave { pager, index } => patches().leave_tab(pager, Some(index)),
      Job::PageHeight {
         pager,
         contribution,
         height,
      } => patches().page_height(pager, contribution, height),
      Job::Send {
         contribution,
         place,
         index,
      } => profile::send(contribution, &place, index),
      Job::Menu {
         title,
         body,
         items,
         answer,
      } => patches().open_menu(title.as_deref(), body.as_ref(), items, answer),
      Job::CloseMenu { menu, index } => patches().close_menu(menu, index),
      Job::ActionChild {
         action,
         child,
         message,
      } => {
         phoenix_runtime::wasm_action_press(action, Some(child), &message);
         Vec::new()
      },
      Job::OpenPage {
         id,
         title,
         sections,
      } => pages::open_sections(id, &title, sections),
      Job::OpenTree { id, title, root } => pages::open(id, &title, root),
      Job::ReplaceTree { id, root } => patches().replace_tree(id, root),
      Job::TreeEvent { page, event } => {
         tree::event(page, event);
         Vec::new()
      },
      Job::ClosePage(id) => pages::close(id),
      Job::PagePress { page, index } => callback(|engine| page_press(engine, page, index)),
      Job::RefreshHidden => patches().reconcile_hidden(),
      Job::Block {
         contribution,
         place,
         index,
         text,
         input,
      } => profile::block(contribution, &place, index, text, input),
      Job::Evaluate(contribution, place) => evaluate(contribution, place),
      Job::Evaluated(contribution, place, outcome) => {
         patches().evaluated(contribution, place, outcome)
      },
      Job::Press(contribution, place) => press(contribution, &place),
      Job::Suggest => patches().suggested(),
      Job::Pick { input, name } => patches().pick(input, &name),
      Job::Submit { input, text, frame } => commands::submit(input, &text, &frame),
      Job::InsertComposer { text, answer } => commands::insert_composer(&text, &answer),
      Job::Emoji { input, id, frame } => emoji::pick(input, &id, &frame),
      Job::Sticker { id, frame } => emoji::pick_sticker_press(&id, &frame),
      Job::RefreshPropPatches => patches().refresh_list_patches(),
      Job::UpdateNode { node, props } => vec![Op::Update { id: node, props }],
      Job::ViewEvent {
         node,
         event,
         payload,
         aid,
         message_id,
         frame,
      } => {
         view_event(
            node,
            event,
            &payload,
            aid.as_deref(),
            message_id.as_deref(),
            frame,
         )
      },
      Job::NodeCreated { watchers, info } => node_created(&watchers, &info),
      Job::ShowBanner(spec) => patches().show_banner(spec),
      Job::FlushBanners => patches().flush_banners(),
      Job::DismissBanner(id) => banners::dismiss(id),
      Job::BannerPressed(id) => banners::pressed(id),
      Job::Mount {
         id,
         parent,
         before,
         node,
      } => patches().open_mount(id, parent, before, node),
      Job::Unmount(id) => mount::close(id),
      Job::MountCallback {
         mount,
         callback: id,
      } => callback(|engine| mount_callback(engine, mount, id)),
   }
}

fn node_created(watchers: &[u64], info: &NodeInfo) -> Vec<Op> {
   if watchers.contains(&double_tap::ID) {
      double_tap::sheet_opened(info);
   }
   callback(|engine| view::node_created(engine, watchers, info))
}

fn callback(call: impl FnOnce(&Engine)) -> Vec<Op> {
   if let Some(engine) = phoenix_runtime::engine() {
      call(&engine);
   }
   Vec::new()
}

fn press(contribution: ContributionId, place: &Place) -> Vec<Op> {
   let context = press_context(place);
   if wasm::press(contribution, context.message.as_deref()) {
      return Vec::new();
   }
   callback(|engine| {
      ui_press(engine, contribution, &context);
   })
}

fn evaluate(contribution: ContributionId, place: Place) -> Vec<Op> {
   let target = patches()
      .contributions
      .iter()
      .find(|known| known.id == contribution)
      .map(|known| known.target);
   if target.is_some_and(Target::decorates) {
      return decorate(contribution, place);
   }
   if let Place::User(Some(user)) = &place
      && wasm::tab_opened(contribution, user)
   {
      return Vec::new();
   }
   let context = if target == Some(Target::Action) {
      press_context(&place)
   } else {
      UiContext {
         channel_id:      patches().channel.clone(),
         message_id:      match &place {
            Place::Message(id) => Some(id.clone()),
            _ => None,
         },
         user_id:         match &place {
            Place::User(id) => id.clone(),
            _ => None,
         },
         current_user_id: None,
         message:         None,
      }
   };
   let owned = match &place {
      _ if target == Some(Target::Action) => {
         wasm::visible(contribution, context.message.as_deref())
      },
      Place::Message(id) | Place::User(Some(id)) => wasm::render(contribution, id),
      _ => None,
   };
   let outcome = owned.or_else(|| {
      phoenix_runtime::engine()
         .and_then(|engine| ui_evaluate(&engine, contribution, &place, &context))
   });
   outcome.map_or_else(Vec::new, |outcome| {
      patches().evaluated(contribution, place, outcome)
   })
}

fn decorate(contribution: ContributionId, place: Place) -> Vec<Op> {
   let known = patches().users.get(&place).cloned();
   let user = known.unwrap_or_else(|| {
      let user = match &place {
         Place::User(user) => user.clone(),
         Place::Message(message) => message_author(message),
         Place::Channel(channel) => dm_recipient(channel),
         Place::MessageNear { .. } | Place::Screen => None,
      };
      let mut state = patches();
      if state.users.len() >= RESULTS_CAP {
         state.users.clear();
      }
      state.users.insert(place.clone(), user.clone());
      user
   });
   let Some(user) = user else {
      return patches().evaluated(contribution, place, Outcome::Text(None));
   };
   if let Some(outcome) = wasm::render(contribution, &user) {
      return patches().evaluated(contribution, place, outcome);
   }
   let context = UiContext {
      user_id: Some(user),
      ..UiContext::default()
   };
   let outcome = phoenix_runtime::engine()
      .and_then(|engine| ui_evaluate(&engine, contribution, &place, &context));
   outcome.map_or_else(Vec::new, |outcome| {
      patches().evaluated(contribution, place, outcome)
   })
}

fn cached<T: for<'de> Deserialize<'de>>(table: &str, key: String) -> Option<T> {
   let database = store::database(&phoenix_runtime::state()?.files_dir()).ok()?;
   let sql = format!("SELECT CAST(v AS TEXT) AS v FROM {table} WHERE k LIKE ? LIMIT 1");
   let rows = store::query(&database, &sql, &[key])
      .inspect_err(|err| log::warn!("patches: {table}: {err}"))
      .ok()?;
   serde_json::from_str(rows.first("v")?.text()?).ok()
}

fn message_author(message: &str) -> Option<String> {
   #[derive(Deserialize)]
   struct Message {
      author: Author,
   }
   cached::<Message>("messages", format!("%:{message:0>20}"))
      .map(|message| message.author.id.into())
}

#[derive(Deserialize)]
struct Author {
   id: Snowflake,
}

fn grouped_without_text(message: &str, previous: &str) -> bool {
   #[derive(Deserialize)]
   struct Message {
      author:  Author,
      #[serde(default)]
      content: String,
   }
   let parse = |json| serde_json::from_str::<Message>(json).ok();
   let (Some(message), Some(previous)) = (parse(message), parse(previous)) else {
      return false;
   };
   message.content.is_empty() && String::from(message.author.id) == String::from(previous.author.id)
}

fn dm_recipient(channel: &str) -> Option<String> {
   #[derive(Deserialize)]
   struct Channel {
      r#type:        u8,
      recipient_ids: Vec<Snowflake>,
   }
   let channel = cached::<Channel>("channels", format!("{:0>20}:{channel:0>20}", 0))?;
   let [user] = <[Snowflake; 1]>::try_from(channel.recipient_ids).ok()?;
   (channel.r#type == 1).then(|| user.into())
}

fn view_event(
   node: i32,
   event: Key,
   payload: &Value,
   aid: Option<&str>,
   message_id: Option<&str>,
   frame: Option<Vec<u8>>,
) -> Vec<Op> {
   let context = message_id.map(|id| press_context(&Place::Message(id.to_owned())));
   let message = context.as_ref().and_then(|context| context.message.as_deref());
   if message.is_some_and(|message| double_tap::tapped(node, event, payload, message)) {
      return Vec::new();
   }
   let consumed = phoenix_runtime::engine().is_some_and(|engine| {
      view::view_event(
         &engine,
         node,
         event,
         payload,
         aid,
         context.as_ref(),
         frame.is_some(),
      )
   });
   if let Some(frame) = frame
      && !consumed
   {
      patches().resent.push(frame.clone());
      if !bridge::inject(&frame) {
         patches().resent.retain(|sent| *sent != frame);
         log::warn!("patches: view event re-inject failed");
      }
   }
   Vec::new()
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Snowflake {
   Text(String),
   Number(u64),
}

impl From<Snowflake> for String {
   fn from(id: Snowflake) -> Self {
      match id {
         Snowflake::Text(text) => text,
         Snowflake::Number(number) => number.to_string(),
      }
   }
}

#[derive(Deserialize)]
struct Me {
   id: Snowflake,
}

#[derive(Deserialize)]
struct Selected {
   channel_id: Snowflake,
}

pub fn press_context(place: &Place) -> UiContext {
   let database =
      phoenix_runtime::state().and_then(|state| store::database(&state.files_dir()).ok());
   let rows = |sql: &str, args: &[String]| {
      let database = database.as_ref()?;
      store::query(database, sql, args)
         .inspect_err(|err| log::warn!("patches: {sql}: {err}"))
         .ok()
   };
   let message = |id: &str| {
      let found = rows("SELECT k, v FROM messages WHERE k LIKE ? LIMIT 1", &[
         format!("%:{id:0>20}"),
      ]);
      let text = |column| found.as_ref()?.first(column)?.text();
      let channel =
         text("k").and_then(|key| Some(key.split(':').next()?.trim_start_matches('0').to_owned()));
      (channel, text("v").map(str::to_owned))
   };

   let near = |anchor: &str, offset: i32| {
      let found = rows("SELECT k FROM messages WHERE k LIKE ? LIMIT 1", &[format!(
         "%:{anchor:0>20}"
      )])?;
      let anchor = found.first("k")?.text()?;
      let channel = anchor.split(':').next()?;
      let (compare, order) = if offset > 0 {
         (">", "ASC")
      } else {
         ("<", "DESC")
      };
      let skip = offset.unsigned_abs().checked_sub(1)?;
      let sql = format!(
         "SELECT k, CAST(v AS TEXT) AS v FROM messages WHERE k {compare} ? AND k LIKE ? ORDER BY \
          k {order} LIMIT 1 OFFSET {skip}"
      );
      let target = rows(&sql, &[anchor.to_owned(), format!("{channel}:%")])?;
      let key = target.first("k")?.text()?;
      let previous = rows(
         "SELECT CAST(v AS TEXT) AS v FROM messages WHERE k < ? AND k LIKE ? ORDER BY k DESC \
          LIMIT 1",
         &[key.to_owned(), format!("{channel}:%")],
      )?;
      if !grouped_without_text(target.first("v")?.text()?, previous.first("v")?.text()?) {
         return None;
      }
      Some(key.rsplit(':').next()?.trim_start_matches('0').to_owned())
   };

   let mut context = UiContext::default();
   if let Place::MessageNear { anchor, offset } = place
      && let Some(id) = near(anchor, *offset)
   {
      (context.channel_id, context.message) = message(&id);
      context.message_id = Some(id);
   }
   if let Place::Message(id) = place {
      (context.channel_id, context.message) = message(id);
      context.message_id = Some(id.clone());
   }
   if let Place::User(id) = place {
      context.user_id.clone_from(id);
   }
   let meta = |key: &str| {
      let database = database.as_ref()?;
      store::meta(database, key)
         .inspect_err(|err| log::warn!("patches: meta {key}: {err}"))
         .ok()
         .flatten()
   };
   context.current_user_id = meta("me")
      .and_then(|me| serde_json::from_str::<Me>(&me).ok())
      .map(|me| me.id.into());
   if context.channel_id.is_none() {
      context.channel_id = meta("selected")
         .and_then(|selected| serde_json::from_str::<Selected>(&selected).ok())
         .map(|selected| selected.channel_id.into());
   }
   if context.channel_id.is_none() {
      let newest = patches().newest_message();
      context.channel_id = newest.and_then(|id| message(&id).0);
   }
   if context.channel_id.is_some() {
      patches().channel.clone_from(&context.channel_id);
   }
   context
}

impl Patches {
   fn newest_message(&self) -> Option<String> {
      self
         .anchors
         .get(&Target::Content)?
         .iter()
         .filter_map(|id| message_id(self.mirror.accessibility_id(*id)?))
         .max_by_key(|id| (id.len(), *id))
         .map(str::to_owned)
   }
}
