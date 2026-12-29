use std::{
   ffi::c_void,
   ptr,
   sync::{
      OnceLock,
      atomic::{
         AtomicUsize,
         Ordering,
      },
   },
};

use phoenix_runtime::Person;
use phoenix_sigs::locate::profile_card::{
   self,
   ProfileCard,
};

use crate::gpui::ClosureTable;

const NAME: &str = "Workspace";
const NO_SOURCES: usize = align_of::<&str>();

#[repr(C, align(8))]
#[derive(Clone, Copy)]
struct Workspace {
   id:     u64,
   counts: usize,
   kind:   [u64; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Context {
   app:       *mut c_void,
   workspace: Workspace,
}

#[repr(C)]
struct Maybe {
   some:  u64,
   value: u64,
}

#[repr(C)]
struct OpenCard {
   guild:         Maybe,
   channel:       Maybe,
   message:       Maybe,
   sources:       usize,
   sources_count: usize,
   user:          u64,
   at:            [f32; 2],
   beside:        u32,
   target:        [f32; 4],
}

#[repr(C)]
struct Env {
   card:      OpenCard,
   window:    *mut c_void,
   workspace: Workspace,
   open:      OpenFn,
}

type OpenFn = unsafe extern "C" fn(*mut c_void, *mut OpenCard, *mut c_void, *mut Context);
type UpdateFn = unsafe extern "C" fn(
   *mut c_void,
   *const Workspace,
   *const u8,
   usize,
   *mut c_void,
   *const ClosureTable,
);

struct Calls {
   open:        OpenFn,
   update:      UpdateFn,
   window_kind: [u64; 2],
}

static CALLS: OnceLock<Calls> = OnceLock::new();
static COUNTS: AtomicUsize = AtomicUsize::new(0);
static OPEN_VTBL: ClosureTable = ClosureTable::sized(
   open_in as *const c_void,
   size_of::<Env>(),
   align_of::<Env>(),
);

pub fn install(ix: &crate::located::LazyMap<'_>) {
   let found = crate::located::get("profile_card::profile_card", || {
      profile_card::profile_card(ix)
   })
   .and_then(|found| Ok((found, crate::located::TEXT_FIELDS.get(ix)?.write.update)));
   match found {
      Ok((ProfileCard { open, window_kind }, update)) => {
         let calls = unsafe {
            Calls {
               open: std::mem::transmute::<usize, OpenFn>(open),
               update: std::mem::transmute::<usize, UpdateFn>(update),
               window_kind,
            }
         };
         if CALLS.set(calls).is_ok() {
            log::info!("profile card: open @ {open:#x}");
         }
      },
      Err(err) => log::warn!("profile card: {err}, plugins can't open Discord's profile card"),
   }
}

pub fn ready() -> bool {
   CALLS.get().is_some() && crate::edge_scroll::knows_bounds() && crate::redraw::knows_entities()
}

pub unsafe fn remember(context: *const c_void) {
   if CALLS.get().is_some() && !context.is_null() {
      COUNTS.store(
         unsafe { (*context.cast::<Context>()).workspace.counts },
         Ordering::Relaxed,
      );
   }
}

pub unsafe fn open(
   person: Person,
   [left, top, width, height]: [f32; 4],
   window: *mut c_void,
   app: *mut c_void,
) {
   let Some(calls) = CALLS.get() else {
      return;
   };
   if window.is_null() || app.is_null() {
      return;
   }
   let counts = COUNTS.load(Ordering::Relaxed);
   let windows = unsafe { crate::redraw::entities_of(app, calls.window_kind) };
   let Some(&(id, kind)) = windows.first().filter(|_| counts != 0) else {
      log::warn!("profile card: Discord's window was not found, the card stays closed");
      return;
   };
   let workspace = Workspace { id, counts, kind };
   let maybe = |id: Option<u64>| {
      Maybe {
         some:  u64::from(id.is_some()),
         value: id.unwrap_or_default(),
      }
   };
   let mut env = Env {
      card: OpenCard {
         guild:         maybe(person.guild),
         channel:       maybe(person.channel),
         message:       maybe(None),
         sources:       NO_SOURCES,
         sources_count: 0,
         user:          person.user,
         at:            [left + width, top],
         beside:        1,
         target:        [left, top, width, height],
      },
      window,
      workspace,
      open: calls.open,
   };
   unsafe {
      (calls.update)(
         app,
         &raw const workspace,
         NAME.as_ptr(),
         NAME.len(),
         (&raw mut env).cast::<c_void>(),
         &raw const OPEN_VTBL,
      );
   }
}

unsafe extern "C" fn open_in(
   env: *mut Env,
   workspace: *mut c_void,
   _methods: *const c_void,
   app: *mut c_void,
) {
   if env.is_null() || workspace.is_null() || app.is_null() {
      return;
   }
   let env = unsafe { &mut *env };
   let mut context = Context {
      app,
      workspace: env.workspace,
   };
   unsafe {
      (env.open)(
         workspace,
         ptr::from_mut(&mut env.card),
         env.window,
         &raw mut context,
      )
   };
}

#[cfg(test)]
mod tests {
   use std::mem::offset_of;

   use super::*;

   #[test]
   fn a_card_is_laid_out_like_discords_action() {
      assert_eq!(size_of::<OpenCard>(), 0x68);
      assert_eq!(offset_of!(OpenCard, channel), 0x10);
      assert_eq!(offset_of!(OpenCard, message), 0x20);
      assert_eq!(offset_of!(OpenCard, sources), 0x30);
      assert_eq!(offset_of!(OpenCard, user), 0x40);
      assert_eq!(offset_of!(OpenCard, at), 0x48);
      assert_eq!(offset_of!(OpenCard, beside), 0x50);
      assert_eq!(offset_of!(OpenCard, target), 0x54);
   }

   #[test]
   fn a_context_holds_the_app_and_the_workspace_handle() {
      assert_eq!(size_of::<Workspace>(), 0x20);
      assert_eq!(offset_of!(Context, workspace), 8);
   }
}
