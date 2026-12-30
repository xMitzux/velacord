use std::{
   ffi::c_void,
   sync::{
      Mutex,
      MutexGuard,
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

use crate::{
   detour::Original,
   gpui::ClosureTable,
   located::{
      self,
      LazyMap,
      OrWarn,
   },
   switches::locked,
};

const NAME: &str = "Workspace";
const ANSWER_LIMIT: Duration = Duration::from_secs(5);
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
   request:   RequestCall,
}

type RequestCall = unsafe extern "C" fn(*mut c_void, u64, u64, bool, *mut Context);
type SessionCall = unsafe extern "C" fn(*const Context) -> usize;
type UpdateCall = unsafe extern "C" fn(
   *mut c_void,
   *const Workspace,
   *const u8,
   usize,
   *mut c_void,
   *const ClosureTable,
);

struct Asked {
   id:      u64,
   channel: u64,
   answer:  Sender<Result<(), VoiceRefusal>>,
}

static REQUEST: Original<RequestCall> = Original::new();
static UPDATE: Original<UpdateCall> = Original::new();
static SESSION: Original<SessionCall> = Original::new();
static WORKSPACE: Mutex<Option<Workspace>> = Mutex::new(None);
static ASKED: Mutex<Vec<Asked>> = Mutex::new(Vec::new());
static JOIN_VTBL: ClosureTable = ClosureTable::holding::<Env>(join_in as *const c_void);

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let without = "plugins can't join voice channels";
   let found = located::get("voice_request::voice_request", || {
      voice_request::voice_request(ix)
   });
   if let Some(VoiceRequest { request, session }) = found.or_warn("voice request", without)
      && let Some(fields) = located::TEXT_FIELDS
         .get(ix)
         .or_warn("voice request", without)
      && unsafe { SESSION.at_entry(image, session, session_seen, "voice request") }
   {
      UPDATE.point_at(fields.write.update);
      REQUEST.point_at(request);
      log::info!("voice request: join @ {request:#x}, workspace seen @ {session:#x}");
   }
}

unsafe extern "C" fn session_seen(context: *const Context) -> usize {
   if !context.is_null() {
      let workspace = unsafe { (*context).workspace };
      let mut seen = locked(&WORKSPACE);
      if seen.is_none_or(|seen| seen.id != workspace.id) {
         *seen = Some(workspace);
      }
   }
   unsafe { SESSION.function()(context) }
}

fn asked() -> MutexGuard<'static, Vec<Asked>> {
   locked(&ASKED)
}

pub fn waiting() -> bool {
   !asked().is_empty()
}

pub fn stop_trying() {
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
   static NEXT: AtomicU64 = AtomicU64::new(1);

   if !REQUEST.is_hooked() {
      return Err(VoiceRefusal::NotOnThisPlatform);
   }
   if phoenix_runtime::own_voice::placed_in(channel) {
      return Ok(());
   }
   if locked(&WORKSPACE).is_none() {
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
   told.recv_timeout(ANSWER_LIMIT).unwrap_or_else(|_| {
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
   let (Some(request), Some(update)) = (REQUEST.known(), UPDATE.known()) else {
      return Err(VoiceRefusal::NotOnThisPlatform);
   };
   let workspace = locked(&WORKSPACE)
      .filter(|workspace| unsafe { crate::redraw::entity_is_live(app, workspace.id) })
      .ok_or(VoiceRefusal::NotReady)?;
   let mut env = Env {
      channel,
      workspace,
      request,
   };
   log::info!("voice request: asking Discord to join channel {channel}");
   unsafe {
      update(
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
      stop_trying();
      assert!(!waiting());
      assert_eq!(told.recv(), Ok(Err(VoiceRefusal::Failed)));
   }
}
