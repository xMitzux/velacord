use std::{
   ffi::c_void,
   fmt::Write as _,
   fs,
   ops::Range,
   path::{
      Path,
      PathBuf,
   },
   ptr,
   sync::{
      OnceLock,
      atomic::{
         AtomicUsize,
         Ordering,
      },
   },
};

const FILE: &str = "last-crash.txt";
const ACCESS_VIOLATION: u32 = 0xC000_0005;
const KEEP_SEARCHING: i32 = 0;
const STACK_READ: usize = 0x10000;
const ADDRESSES_KEPT: usize = 60;

type Handler = unsafe extern "system" fn(*const Pointers) -> i32;

#[repr(C)]
struct Pointers {
   record:  *const u32,
   context: *const u8,
}

#[link(name = "kernel32")]
unsafe extern "system" {
   fn AddVectoredExceptionHandler(first: u32, handler: Handler) -> *mut c_void;
   fn GetModuleHandleW(name: *const u16) -> *mut c_void;
   fn GetModuleHandleExW(flags: u32, name: *const u16, module: *mut *mut c_void) -> i32;
   fn GetCurrentThreadStackLimits(low: *mut usize, high: *mut usize);
}

static REPORT: OnceLock<PathBuf> = OnceLock::new();
static SEEN: AtomicUsize = AtomicUsize::new(0);

pub fn watch(home: &Path) {
   if REPORT.set(home.join(FILE)).is_ok() {
      unsafe { AddVectoredExceptionHandler(1, on_exception) };
   }
}

unsafe extern "system" fn on_exception(pointers: *const Pointers) -> i32 {
   const STACK_POINTER: usize = 0x98;
   const INSTRUCTION: usize = 0xF8;

   let Pointers { record, context } = unsafe { pointers.read() };
   if record.is_null() || context.is_null() || unsafe { record.read() } != ACCESS_VIOLATION {
      return KEEP_SEARCHING;
   }
   let register = |at: usize| unsafe { context.add(at).cast::<usize>().read() };
   let count = SEEN.fetch_add(1, Ordering::AcqRel) + 1;
   let text = describe(count, register(INSTRUCTION), register(STACK_POINTER));
   if let Some(report) = REPORT.get() {
      let _ = fs::write(report, text);
   }
   KEEP_SEARCHING
}

fn describe(count: usize, instruction: usize, stack: usize) -> String {
   let modules = [("discord", discord()), ("phoenix", ours())];
   let place = |address: usize| {
      modules
         .iter()
         .find(|(_, range)| range.contains(&address))
         .map(|(name, range)| format!("{name}+{:#x}", address - range.start))
   };
   let first = place(instruction).unwrap_or_else(|| format!("{instruction:#x}"));
   let mut text = format!("access violation {count} at {first}\nstack:\n");

   let (mut low, mut high) = (0, 0);
   unsafe { GetCurrentThreadStackLimits(&raw mut low, &raw mut high) };
   if stack < low {
      return text;
   }
   let end = high.min(stack + STACK_READ);
   let addresses = (stack..end)
      .step_by(size_of::<usize>())
      .take_while(|at| at + size_of::<usize>() <= high)
      .filter_map(|at| {
         Some((
            at - stack,
            place(unsafe { ptr::with_exposed_provenance::<usize>(at).read() })?,
         ))
      });
   for (offset, name) in addresses.take(ADDRESSES_KEPT) {
      let _ = writeln!(text, "  sp+{offset:#x} {name}");
   }
   text
}

fn discord() -> Range<usize> {
   extent(unsafe { GetModuleHandleW(ptr::null()) })
}

fn ours() -> Range<usize> {
   const BY_ADDRESS: u32 = 4;
   const WITHOUT_REFERENCE: u32 = 2;
   let mut module = ptr::null_mut();
   let here: fn() -> Range<usize> = ours;
   unsafe {
      GetModuleHandleExW(
         BY_ADDRESS | WITHOUT_REFERENCE,
         here as *const u16,
         &raw mut module,
      )
   };
   extent(module)
}

fn extent(module: *mut c_void) -> Range<usize> {
   const HEADER_AT: usize = 0x3C;
   const SIZE_AT: usize = 0x50;
   if module.is_null() {
      return 0..0;
   }
   let number = |at: usize| unsafe { module.byte_add(at).cast::<u32>().read_unaligned() } as usize;
   let start = module.addr();
   start..start + number(number(HEADER_AT) + SIZE_AT)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_report_names_the_place_and_the_callers() {
      let here = extent as fn(*mut c_void) -> Range<usize> as usize;
      let stack = [here, 7, here + 1];
      let text = describe(2, here, stack.as_ptr().addr());
      let offset = here - ours().start;
      let lines: Vec<&str> = text.lines().take(4).collect();
      let name = if discord().contains(&here) {
         "discord"
      } else {
         "phoenix"
      };
      assert_eq!(lines, [
         format!("access violation 2 at {name}+{offset:#x}"),
         "stack:".to_owned(),
         format!("  sp+0x0 {name}+{offset:#x}"),
         format!("  sp+0x10 {name}+{:#x}", offset + 1),
      ]);
      assert!(text.lines().count() <= ADDRESSES_KEPT + 2);
   }

   #[test]
   fn an_unknown_place_is_shown_as_it_is() {
      assert_eq!(describe(1, 0x10, 0), "access violation 1 at 0x10\nstack:\n");
   }
}
