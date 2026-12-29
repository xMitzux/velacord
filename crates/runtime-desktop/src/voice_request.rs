use std::{
   ffi::c_void,
   sync::{
      Mutex,
      MutexGuard,
      OnceLock,
      PoisonError,
      atomic::{
         AtomicU64,
         Ordering,
      },
      mpsc::{
         self,
         Sender,
      },
   },
   time::Duration,
};

use phoenix_hook::image::Image;
use phoenix_runtime::VoiceRefusal;
use phoenix_sigs::locate::voice_request::{
   self,
   VoiceRequest,
};

use crate::gpui::ClosureTable;

const NAME: &str = "Workspace";
const ANSWER_WAIT: Duration = Duration::from_secs(5);
const ASK_FIRST: bool = false;

#[repr(C, align(8))]
#[derive(Clone, Copy)]
struct Workspace {
   id:     u64,
   counts: usize,
   kind:   [u64; 2],
}

#[repr(C)]
struct Context {
   app:       *mut c_void,
   workspace: Workspace,
}

#[repr(C)]
struct Env {
   channel:   u64,
   workspace: Workspace,
   request:   RequestFn,
}

type RequestFn = unsafe extern "C" fn(*mut c_void, u64, u64, bool, *mut Context);
type SessionFn = unsafe extern "C" fn(*const Context) -> usize;
type UpdateFn = unsafe extern "C" fn(
   *mut c_void,
   *const Workspace,
   *const u8,
   usize,
   *mut c_void,
   *const ClosureTable,
);

struct Calls {
   request: RequestFn,
   update:  UpdateFn,
}

struct Asked {
   id:      u64,
   channel: u64,
   answer:  Sender<Result<(), VoiceRefusal>>,
}

static CALLS: OnceLock<Calls> = OnceLock::new();
static SESSION: OnceLock<SessionFn> = OnceLock::new();
static SEEN: AtomicU64 = AtomicU64::new(0);
static WORKSPACE: Mutex<Option<Workspace>> = Mutex::new(None);
static ASKED: Mutex<Vec<Asked>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);
static JOIN_VTBL: ClosureTable = ClosureTable::sized(
   join_in as *const c_void,
   size_of::<Env>(),
   align_of::<Env>(),
);

pub fn install(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   let found = crate::located::get("voice_request::voice_request", || {
      voice_request::voice_request(ix)
   });
   let VoiceRequest { request, session } = match found {
      Ok(found) => found,
      Err(err) => {
         log::warn!("voice request: {err}, plugins can't join voice channels");
         return;
      },
   };
   let update = match crate::located::TEXT_FIELDS.get(ix) {
      Ok(fields) => fields.write.update,
      Err(err) => {
         log::warn!("voice request: {err}, plugins can't join voice channels");
         return;
      },
   };
   let Some(original) = (unsafe {
      crate::hook::<SessionFn>(
         image,
         session,
         seen_session as *const () as usize,
         "voice request",
      )
   }) else {
      return;
   };
   let _ = SESSION.set(original);
   let calls = unsafe {
      Calls {
         request: std::mem::transmute::<usize, RequestFn>(request),
         update:  std::mem::transmute::<usize, UpdateFn>(update),
      }
   };
   if CALLS.set(calls).is_ok() {
      log::info!("voice request: join @ {request:#x}, workspace seen @ {session:#x}");
   }
}

unsafe extern "C" fn seen_session(context: *const Context) -> usize {
   if !context.is_null() {
      let workspace = unsafe { (*context).workspace };
      if SEEN.load(Ordering::Relaxed) != workspace.id {
         *WORKSPACE.lock().unwrap_or_else(PoisonError::into_inner) = Some(workspace);
         SEEN.store(workspace.id, Ordering::Relaxed);
      }
   }
   let original = *SESSION.wait();
   unsafe { original(context) }
}

fn asked() -> MutexGuard<'static, Vec<Asked>> {
   ASKED.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn waiting() -> bool {
   !asked().is_empty()
}

pub fn give_up() {
   for Asked {
      channel, answer, ..
   } in std::mem::take(&mut *asked())
   {
      log::info!("voice request: Discord is closing, channel {channel} was not joined");
      if answer.send(Err(VoiceRefusal::Failed)).is_err() {
         log::info!("voice request: nobody waits for channel {channel} any more");
      }
   }
}

pub fn join(channel: u64) -> Result<(), VoiceRefusal> {
   if CALLS.get().is_none() {
      return Err(VoiceRefusal::NotOnThisPlatform);
   }
   if phoenix_runtime::own_voice::placed_in(channel) {
      return Ok(());
   }
   if SEEN.load(Ordering::Relaxed) == 0 {
      return Err(VoiceRefusal::NotReady);
   }
   let id = NEXT.fetch_add(1, Ordering::Relaxed);
   let (answer, told) = mpsc::channel();
   asked().push(Asked {
      id,
      channel,
      answer,
   });
   if !crate::redraw::kick() {
      asked().retain(|ask| ask.id != id);
      return Err(VoiceRefusal::NotReady);
   }
   told.recv_timeout(ANSWER_WAIT).unwrap_or_else(|_| {
      asked().retain(|ask| ask.id != id);
      log::warn!("voice request: Discord's window did not answer for channel {channel}");
      Err(VoiceRefusal::Failed)
   })
}

pub unsafe fn run(app: *mut c_void) {
   for Asked {
      channel, answer, ..
   } in std::mem::take(&mut *asked())
   {
      if answer.send(unsafe { ask(app, channel) }).is_err() {
         log::info!("voice request: nobody waits for channel {channel} any more");
      }
   }
}

unsafe fn ask(app: *mut c_void, channel: u64) -> Result<(), VoiceRefusal> {
   let calls = CALLS.get().ok_or(VoiceRefusal::NotOnThisPlatform)?;
   let workspace = WORKSPACE
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .filter(|workspace| unsafe { crate::redraw::entity_is_live(app, workspace.id) })
      .ok_or(VoiceRefusal::NotReady)?;
   let mut env = Env {
      channel,
      workspace,
      request: calls.request,
   };
   log::info!("voice request: asking Discord to join channel {channel}");
   unsafe {
      (calls.update)(
         app,
         &raw const workspace,
         NAME.as_ptr(),
         NAME.len(),
         (&raw mut env).cast::<c_void>(),
         &raw const JOIN_VTBL,
      );
   }
   Ok(())
}

unsafe extern "C" fn join_in(
   env: *const Env,
   workspace: *mut c_void,
   _vtbl: *const c_void,
   app: *mut c_void,
) {
   if env.is_null() || workspace.is_null() || app.is_null() {
      return;
   }
   let env = unsafe { &*env };
   let mut context = Context {
      app,
      workspace: env.workspace,
   };
   unsafe {
      (env.request)(
         workspace,
         env.channel,
         env.channel,
         ASK_FIRST,
         &raw mut context,
      )
   };
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_context_holds_the_app_and_the_workspace_handle() {
      assert_eq!(size_of::<Workspace>(), 0x20);
      assert_eq!(size_of::<Context>(), 0x28);
      assert_eq!(std::mem::offset_of!(Context, workspace), 8);
      assert_eq!(std::mem::offset_of!(Workspace, counts), 8);
   }

   #[test]
   fn closing_answers_everyone_who_waits() {
      let (answer, told) = mpsc::channel();
      asked().push(Asked {
         id: 0,
         channel: 1,
         answer,
      });
      assert!(waiting());
      give_up();
      assert!(!waiting());
      assert_eq!(told.recv(), Ok(Err(VoiceRefusal::Failed)));
   }
}
