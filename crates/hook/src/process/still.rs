use std::{
   ffi::c_void,
   io::{
      self,
      Write as _,
   },
   mem::{
      self,
      ManuallyDrop,
   },
   ptr,
   sync::atomic::{
      AtomicPtr,
      AtomicU32,
      AtomicUsize,
      Ordering,
   },
   time::{
      Duration,
      Instant,
   },
};

use libc::{
   c_int,
   c_long,
   pid_t,
   sigaction,
   siginfo_t,
   ucontext_t,
};

const LONGEST_WAIT: Duration = Duration::from_millis(50);
const WAIT: c_int = libc::FUTEX_WAIT | libc::FUTEX_PRIVATE_FLAG;
const WAKE: c_int = libc::FUTEX_WAKE | libc::FUTEX_PRIVATE_FLAG;

#[cfg(target_arch = "x86_64")]
const NEXT_AT: usize = libc::REG_RIP as usize;

static ROUND: AtomicU32 = AtomicU32::new(0);
static HELD: AtomicUsize = AtomicUsize::new(0);
static GONE: AtomicUsize = AtomicUsize::new(0);
static STEPS: AtomicPtr<(usize, usize)> = AtomicPtr::new(ptr::null_mut());
static STEP_COUNT: AtomicUsize = AtomicUsize::new(0);

const fn is_open(round: u32) -> bool {
   round % 2 == 1
}

#[cfg(target_arch = "x86_64")]
unsafe fn next_of<'c>(context: *mut c_void) -> &'c mut usize {
   let context = context.cast::<ucontext_t>();
   unsafe { &mut *(&raw mut (*context).uc_mcontext.gregs[NEXT_AT]).cast::<usize>() }
}

#[cfg(target_arch = "aarch64")]
unsafe fn next_of<'c>(context: *mut c_void) -> &'c mut usize {
   let context = context.cast::<ucontext_t>();
   unsafe { &mut *(&raw mut (*context).uc_mcontext.pc).cast::<usize>() }
}

fn wait_while(round: u32) {
   let word = ROUND.as_ptr();
   while ROUND.load(Ordering::Acquire) == round {
      unsafe { libc::syscall(libc::SYS_futex, word, WAIT, round, ptr::null::<c_void>()) };
   }
}

unsafe extern "C" fn hold(_: c_int, _: *mut siginfo_t, context: *mut c_void) {
   let errno = unsafe { *libc::__errno_location() };
   HELD.fetch_add(1, Ordering::SeqCst);
   let round = ROUND.load(Ordering::SeqCst);
   if is_open(round) {
      wait_while(round);
      let next = unsafe { next_of(context) };
      let steps = STEPS.load(Ordering::Acquire);
      for at in 0..STEP_COUNT.load(Ordering::Acquire) {
         let (from, to) = unsafe { steps.add(at).read() };
         if *next == from {
            *next = to;
            break;
         }
      }
   }
   GONE.fetch_add(1, Ordering::SeqCst);
   unsafe { *libc::__errno_location() = errno };
}

struct Tasks {
   folder: c_int,
   buffer: [u64; 512],
}

impl Tasks {
   fn open() -> io::Result<Self> {
      let folder = unsafe {
         libc::open(c"/proc/self/task".as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC)
      };
      if folder < 0 {
         return Err(io::Error::last_os_error());
      }
      Ok(Self { folder, buffer: [0; 512] })
   }

   fn each(&mut self, mut visit: impl FnMut(pid_t)) {
      const LENGTH_AT: usize = 16;
      const NAME_AT: usize = 19;

      loop {
         let room = size_of_val(&self.buffer);
         let read =
            unsafe { libc::syscall(libc::SYS_getdents64, self.folder, self.buffer.as_mut_ptr(), room) };
         let Some(read) = usize::try_from(read).ok().filter(|read| *read > 0) else {
            return;
         };
         let bytes = self.buffer.as_ptr().cast::<u8>();
         let mut at = 0;
         while at < read {
            let byte = |disp: usize| unsafe { bytes.add(at + disp).read() };
            let digits = (NAME_AT..).map(byte).take_while(u8::is_ascii_digit);
            let id = digits.fold(0, |id, digit| id * 10 + pid_t::from(digit - b'0'));
            if id > 0 {
               visit(id);
            }
            at += usize::from(u16::from_ne_bytes([byte(LENGTH_AT), byte(LENGTH_AT + 1)]));
         }
      }
   }
}

impl Drop for Tasks {
   fn drop(&mut self) {
      unsafe { libc::close(self.folder) };
   }
}

fn wait_for(counter: &AtomicUsize, wanted: usize) -> bool {
   let start = Instant::now();
   while counter.load(Ordering::Acquire) < wanted {
      if start.elapsed() > LONGEST_WAIT {
         return false;
      }
      unsafe { libc::sched_yield() };
   }
   true
}

struct Signal {
   number: c_int,
   before: sigaction,
}

impl Signal {
   fn unused(from: c_int) -> io::Result<Self> {
      let free = (libc::SIGRTMIN()..=from).rev().find_map(Self::take);
      free.ok_or_else(|| io::Error::other("every signal is in use"))
   }

   fn take(number: c_int) -> Option<Self> {
      let mut before: sigaction = unsafe { mem::zeroed() };
      let known = unsafe { libc::sigaction(number, ptr::null(), &raw mut before) } == 0;
      if !known || before.sa_sigaction != libc::SIG_DFL && before.sa_sigaction != hold as *const () as usize {
         return None;
      }
      let mut handler: sigaction = unsafe { mem::zeroed() };
      handler.sa_sigaction = hold as *const () as usize;
      handler.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART | libc::SA_ONSTACK;
      let taken = unsafe { libc::sigaction(number, &raw const handler, ptr::null_mut()) } == 0;
      taken.then_some(Self { number, before })
   }

   fn send(&self, task: pid_t) -> io::Result<()> {
      let process = c_long::from(unsafe { libc::getpid() });
      if unsafe { libc::syscall(libc::SYS_tgkill, process, c_long::from(task), self.number) } == 0 {
         return Ok(());
      }
      Err(io::Error::last_os_error())
   }

   fn give_back(&self) {
      unsafe { libc::sigaction(self.number, &raw const self.before, ptr::null_mut()) };
   }
}

fn blocks(task: pid_t, signal: c_int) -> bool {
   const FIELD: &[u8] = b"\nSigBlk:\t";
   let mut path = [0_u8; 48];
   let mut text = [0_u8; 2048];
   if write!(path.as_mut_slice(), "/proc/self/task/{task}/status\0").is_err() {
      return false;
   }
   let file = unsafe { libc::open(path.as_ptr().cast(), libc::O_RDONLY | libc::O_CLOEXEC) };
   if file < 0 {
      return false;
   }
   let read = unsafe { libc::read(file, text.as_mut_ptr().cast(), text.len()) };
   unsafe { libc::close(file) };
   let text = &text[..usize::try_from(read).unwrap_or(0)];
   let field = text.windows(FIELD.len()).position(|field| field == FIELD);
   let digits = field.and_then(|at| text.get(at + FIELD.len()..)).and_then(|rest| rest.first_chunk::<16>());
   let digit = |digit: &u8| char::from(*digit).to_digit(16).map_or(0, u64::from);
   let blocked = digits.map_or(0, |digits| digits.iter().fold(0, |mask, next| mask << 4 | digit(next)));
   blocked >> (signal - 1) & 1 == 1
}

fn ask_others(signal: &mut Signal, tasks: &mut Tasks) -> io::Result<usize> {
   let own = unsafe { libc::syscall(libc::SYS_gettid) } as pid_t;
   let (mut asked, mut problem) = (0, None);
   tasks.each(|task| {
      while task != own && problem.is_none() && !blocks(task, signal.number) {
         match signal.send(task) {
            Ok(()) => asked += 1,
            Err(gone) if gone.raw_os_error() == Some(libc::ESRCH) => {},
            Err(_) if asked == 0 && signal.number > libc::SIGRTMIN() => {
               signal.give_back();
               match Signal::unused(signal.number - 1) {
                  Ok(next) => *signal = next,
                  Err(none) => problem = Some(none),
               }
               continue;
            },
            Err(refused) => problem = Some(refused),
         }
         break;
      }
   });
   problem.map_or(Ok(asked), Err)
}

pub fn with_others_still(steps: &[(usize, usize)], write: impl FnOnce()) -> io::Result<()> {
   let mut tasks = Tasks::open()?;
   let mut signal = Signal::unused(libc::SIGRTMAX())?;
   let steps = ManuallyDrop::new(steps.to_vec());
   HELD.store(0, Ordering::SeqCst);
   GONE.store(0, Ordering::SeqCst);
   STEPS.store(steps.as_ptr().cast_mut(), Ordering::Release);
   STEP_COUNT.store(steps.len(), Ordering::Release);
   ROUND.fetch_add(1, Ordering::SeqCst);
   let asked = ask_others(&mut signal, &mut tasks);
   let all_held = asked.as_ref().is_ok_and(|asked| wait_for(&HELD, *asked));
   if asked.is_ok() {
      write();
   }
   ROUND.fetch_add(1, Ordering::SeqCst);
   unsafe { libc::syscall(libc::SYS_futex, ROUND.as_ptr(), WAKE, c_int::MAX) };

   let all_gone = wait_for(&GONE, HELD.load(Ordering::SeqCst));
   if all_held && all_gone {
      signal.give_back();
      drop(ManuallyDrop::into_inner(steps));
   }
   asked.map(drop)
}

#[cfg(test)]
mod tests {
   use std::sync::mpsc;

   use super::*;

   #[test]
   fn a_thread_that_blocks_every_signal_is_left_alone() {
      let (name, names) = mpsc::channel();
      let (done, wait) = mpsc::channel::<()>();
      let deaf = std::thread::spawn(move || {
         let mut every = unsafe { mem::zeroed() };
         unsafe {
            libc::sigfillset(&raw mut every);
            libc::pthread_sigmask(libc::SIG_SETMASK, &raw const every, ptr::null_mut());
            name.send(libc::syscall(libc::SYS_gettid) as pid_t).unwrap();
         }
         assert!(wait.recv().is_err());
      });
      let deaf_one = names.recv().unwrap();
      let own = unsafe { libc::syscall(libc::SYS_gettid) } as pid_t;
      assert_eq!([deaf_one, own].map(|task| blocks(task, libc::SIGRTMAX() - 4)), [true, false]);
      drop(done);
      deaf.join().unwrap();
   }
}
