use std::{
   ffi::{
      CStr,
      c_char,
      c_int,
      c_void,
   },
   fmt::Write,
   mem,
   ptr,
   sync::atomic::{
      AtomicBool,
      Ordering,
   },
};

use libc::{
   Dl_info,
   RTLD_DEFAULT,
   SIGBUS,
   SIGFPE,
   SIGILL,
   SIGSEGV,
   siginfo_t,
   sigset_t,
   ucontext_t,
};

const SIGNALS: [c_int; 4] = [SIGSEGV, SIGBUS, SIGILL, SIGFPE];
const ANDROID_LOG_FATAL: c_int = 7;

unsafe extern "C" {
   fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}

static HANDLING: AtomicBool = AtomicBool::new(false);

#[repr(C)]
struct SigchainAction {
   handler: unsafe extern "C" fn(c_int, *mut siginfo_t, *mut c_void) -> bool,
   mask:    sigset_t,
   flags:   u64,
}

struct Line {
   bytes: [u8; 512],
   len:   usize,
}

impl Line {
   const fn new() -> Self {
      Self {
         bytes: [0; 512],
         len:   0,
      }
   }

   fn emit(&mut self) {
      let end = self.len.min(self.bytes.len() - 1);
      self.bytes[end] = 0;
      unsafe {
         __android_log_write(
            ANDROID_LOG_FATAL,
            c"phoenix".as_ptr(),
            self.bytes.as_ptr().cast(),
         );
      }
      self.len = 0;
   }
}

impl Write for Line {
   fn write_str(&mut self, text: &str) -> std::fmt::Result {
      let room = self.bytes.len() - 1 - self.len;
      let take = text.len().min(room);
      self.bytes[self.len..self.len + take].copy_from_slice(&text.as_bytes()[..take]);
      self.len += take;
      Ok(())
   }
}

fn describe(line: &mut Line, label: &str, address: usize) -> bool {
   let _ = write!(line, "fault: {label} {address:#x}");
   let mut info = unsafe { mem::zeroed::<Dl_info>() };
   let known = unsafe { libc::dladdr(address as *const c_void, &raw mut info) } != 0;
   if known {
      if !info.dli_fname.is_null() {
         let name = unsafe { CStr::from_ptr(info.dli_fname) }.to_string_lossy();
         let module = name.rsplit('/').next().unwrap_or(&name);
         let offset = address.wrapping_sub(info.dli_fbase as usize);
         let _ = write!(line, " {module}+{offset:#x}");
      }
      if !info.dli_sname.is_null() {
         let symbol = unsafe { CStr::from_ptr(info.dli_sname) }.to_string_lossy();
         let _ = write!(line, " ({symbol})");
      }
   }
   line.emit();
   known
}

#[cfg(target_arch = "aarch64")]
#[expect(
   clippy::cast_possible_truncation,
   reason = "usize is 64 bits on aarch64"
)]
const fn registers(context: &ucontext_t) -> (usize, usize, usize, usize) {
   let mcontext = &context.uc_mcontext;
   (
      mcontext.pc as usize,
      mcontext.regs[30] as usize,
      mcontext.regs[29] as usize,
      mcontext.sp as usize,
   )
}

#[cfg(target_arch = "arm")]
const fn registers(context: &ucontext_t) -> (usize, usize, usize, usize) {
   let mcontext = &context.uc_mcontext;
   (
      mcontext.arm_pc as usize,
      mcontext.arm_lr as usize,
      mcontext.arm_fp as usize,
      mcontext.arm_sp as usize,
   )
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "arm")))]
const fn registers(_context: &ucontext_t) -> (usize, usize, usize, usize) {
   (0, 0, 0, 0)
}

unsafe extern "C" fn handle(signal: c_int, info: *mut siginfo_t, context: *mut c_void) -> bool {
   let again = HANDLING.swap(true, Ordering::AcqRel);
   let mut line = Line::new();
   let (code, address) = unsafe { ((*info).si_code, (*info).si_addr() as usize) };
   let thread = unsafe { libc::gettid() };
   let _ = write!(
      line,
      "fault: signal {signal} code {code} at {address:#x} on tid {thread}{}",
      if again {
         " (inside the fault logger)"
      } else {
         ""
      }
   );
   line.emit();
   let (pc, lr, mut frame, sp) = registers(unsafe { &*context.cast::<ucontext_t>() });
   if again {
      let _ = write!(line, "fault: pc {pc:#x} lr {lr:#x} sp {sp:#x}");
      line.emit();
      return false;
   }
   describe(&mut line, "pc", pc);
   describe(&mut line, "lr", lr);
   for _ in 0..16 {
      if frame < sp || frame % mem::align_of::<usize>() != 0 {
         break;
      }
      let (previous, ret) = unsafe {
         (
            ptr::read(frame as *const usize),
            ptr::read((frame + mem::size_of::<usize>()) as *const usize),
         )
      };
      if ret == 0 || !describe(&mut line, "frame", ret) {
         break;
      }
      if previous <= frame || previous - frame > 1 << 20 {
         break;
      }
      frame = previous;
   }
   HANDLING.store(false, Ordering::Release);
   false
}

pub fn install() {
   let add = unsafe { libc::dlsym(RTLD_DEFAULT, c"AddSpecialSignalHandlerFn".as_ptr()) };
   if add.is_null() {
      log::warn!("faults: no AddSpecialSignalHandlerFn, faults go unlogged");
      return;
   }
   let add: unsafe extern "C" fn(c_int, *mut SigchainAction) = unsafe { mem::transmute(add) };
   for signal in SIGNALS {
      let mut action = SigchainAction {
         handler: handle,
         mask:    unsafe { mem::zeroed() },
         flags:   0,
      };
      unsafe { add(signal, &raw mut action) };
   }
}
