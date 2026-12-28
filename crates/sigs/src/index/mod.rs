use std::{
   borrow::Cow,
   ops::Range,
   sync::OnceLock,
};

use phoenix_hook::{
   arm64::Insn,
   image::Image,
};

pub mod flow;
mod func;
pub mod op;
pub mod read;
mod stubs;
mod tables;
mod text;
pub(crate) mod thumb;

#[cfg(desktop_locators)]
pub use self::read::{
   BlockCopy,
   Lane,
   Touch,
};
pub(crate) use self::text::LITERAL_REACH;
pub use self::{
   func::{
      Func,
      Funcs,
   },
   op::{
      Isa,
      Native,
      Op,
      Reg,
      Step,
      Value,
   },
   read::{
      Body,
      Line,
      Place,
      RegSet,
      compared,
      last_write,
   },
   tables::{
      PARTS_VERSION,
      Parts,
      Shared,
   },
   text::{
      Location,
      StrSlot,
   },
};
use self::{
   op::Detail,
   tables::{
      Lists,
      Tables,
      across,
   },
};
use crate::{
   Found,
   registry::GatewayRegistry,
};

pub struct Index<'img> {
   pub image: &'img Image<'img>,
   pub isa:   Isa,
   base:      usize,
   functions: Vec<(usize, usize)>,
   tables:    OnceLock<Tables>,
   strs:      OnceLock<Cow<'static, [StrSlot]>>,
   registry:  OnceLock<Found<GatewayRegistry>>,
}

impl<'img> Index<'img> {
   fn empty(image: &'img Image<'img>, isa: Isa) -> Self {
      let starts = image.segments.iter().map(|segment| segment.addr);
      Self {
         image,
         isa,
         base: starts.min().unwrap_or_default(),
         functions: Vec::new(),
         tables: OnceLock::new(),
         strs: OnceLock::new(),
         registry: OnceLock::new(),
      }
   }

   #[must_use]
   pub fn new(image: &'img Image<'img>, isa: Isa) -> Self {
      let mut index = Self::empty(image, isa);
      index.functions = image.functions();
      index.tables = index.tabulate().into();
      index
   }

   pub unsafe fn from_parts(
      image: &'img Image<'img>,
      isa: Isa,
      parts: &'static Parts,
   ) -> Found<Self> {
      let index = Self::empty(image, isa);
      let Lists {
         functions,
         tables,
         strs,
      } = unsafe { parts.lists(index.base) }?;
      Ok(Self {
         functions,
         tables: tables.into(),
         strs: strs.into(),
         ..index
      })
   }

   #[must_use]
   pub fn share(&self) -> Shared<'_> {
      Shared::new(self)
   }

   fn tables(&self) -> &Tables {
      self.tables.get_or_init(Tables::default)
   }

   pub fn registry(&self) -> Found<&GatewayRegistry> {
      let registry = self
         .registry
         .get_or_init(|| GatewayRegistry::locate(self.image).map_err(|err| err.to_string()));
      registry.as_ref().map_err(Clone::clone)
   }

   #[must_use]
   pub fn function(&self, addr: usize) -> Option<Func<'_>> {
      let behind = self.functions.partition_point(|&(start, _)| start <= addr);
      let &(start, end) = self.functions[..behind].last()?;
      let func = Func {
         ix: self,
         start,
         end,
      };
      func.holds(addr).then_some(func)
   }

   pub fn func(&self, start: usize) -> Found<Func<'_>> {
      let func = self.function(start).filter(|func| func.start == start);
      func.ok_or_else(|| format!("no function starts at {start:#x}"))
   }

   pub fn funcs(&self, sites: impl IntoIterator<Item = usize>) -> Funcs<'_> {
      let sites = sites.into_iter();
      Funcs::new(sites.filter_map(|site| self.function(site)).collect())
   }

   #[must_use]
   pub fn is_block_copy(&self, addr: usize) -> bool {
      const HEAD: usize = 8;
      const DISTANCE: u32 = 0xCB01_0000;
      let head = self.func(addr).map(|func| func.head(HEAD));
      head.unwrap_or_default().iter().any(
         |step| matches!(step.native, Native::Arm64(Insn::Other(insn)) if insn & !0x1F == DISTANCE),
      )
   }

   pub fn each_load(&self, targets: Range<usize>) -> impl Iterator<Item = (usize, usize)> + '_ {
      self.range(&self.tables().addrs, targets)
   }

   pub fn loads_of(&self, targets: Range<usize>) -> Vec<(usize, usize)> {
      self.each_load(targets).collect()
   }

   pub fn all_calls(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
      self.range(&self.tables().calls, 0..usize::MAX)
   }

   pub fn call_sites(&self, callee: usize) -> Vec<usize> {
      let calls = self.range(&self.tables().calls, callee..callee + 1);
      calls.map(|(site, _)| site).collect()
   }

   #[must_use]
   pub fn loaders(&self, targets: Range<usize>) -> Funcs<'_> {
      self.funcs(self.each_load(targets).map(|(site, _)| site))
   }

   #[must_use]
   pub fn flat_loaders(&self, targets: Range<usize>) -> Funcs<'_> {
      let loaders = self.loaders(targets).into_iter();
      let sites = loaders.flat_map(|loader| {
         match self.stub(loader.start) {
            Some(_) => self.call_sites(loader.start),
            None => vec![loader.start],
         }
      });
      self.funcs(sites)
   }

   #[must_use]
   pub fn heads(&self, steps: usize, keep: impl Fn(&[Step]) -> bool + Sync) -> Funcs<'_> {
      let longest = match self.isa {
         #[cfg(desktop_locators)]
         Isa::X86_64 { .. } => 15,
         Isa::Aarch64 | Isa::Thumb2 => 4,
      };
      let kept = across(&self.functions, |functions| {
         let mut head = Vec::new();
         let kept = functions.iter().map(|&(start, end)| {
            let span = start..end.min(start + steps * longest);
            op::decode_into(
               self.image,
               self.isa,
               span,
               steps,
               Detail::Everything,
               &mut head,
            );
            (start, keep(&head))
         });
         let kept = kept.filter(|(_, keep)| *keep);
         kept.map(|(start, _)| start).collect::<Vec<_>>()
      });
      self.funcs(kept.into_iter().flatten())
   }
}

#[cfg(test)]
mod tests {
   use phoenix_hook::image::{
      Format,
      FunctionStarts,
      FunctionTable,
      Segment,
   };

   use super::*;

   const CODE: usize = 0x1000;
   const DATA: usize = 0x2000;
   const CALLER: usize = CODE + 0x10;
   const CALLEE: usize = CODE + 0x20;
   const GREETING: &str = "hello";

   fn image() -> Image<'static> {
      const RET: u32 = 0xD65F_03C0;
      const CALL_CALLEE: u32 = 0x9400_0004;
      const LOAD_DATA: u32 = 0x1000_7F60;
      let code = [0, 0, 0, 0, CALL_CALLEE, LOAD_DATA, RET, 0, RET];
      let slot = [DATA as u64 + 16, GREETING.len() as u64];
      let starts = [0x10, 0x10, 0];
      let mut data = slot
         .into_iter()
         .flat_map(u64::to_le_bytes)
         .collect::<Vec<_>>();
      data.extend(GREETING.bytes());
      let list = DATA + data.len();
      data.extend(starts);
      let mut image = Image::new("test", Format::MachO);
      image.table = FunctionTable::Starts(FunctionStarts::new(list, starts.len(), CODE));
      let code = code
         .into_iter()
         .flat_map(u32::to_le_bytes)
         .collect::<Vec<_>>();
      for (addr, bytes) in [(CODE, code), (DATA, data)] {
         image.segments.push(Segment {
            addr,
            bytes: bytes.into(),
            executable: addr == CODE,
            writable: false,
         });
      }
      image
   }

   fn leaked<T>(value: T) -> &'static T {
      Box::leak(Box::new(value))
   }

   #[test]
   fn an_index_finds_calls_loads_and_texts() {
      let image = image();
      let index = Index::new(&image, Isa::Aarch64);
      assert_eq!(index.functions, [(CALLER, CALLEE), (CALLEE, CALLEE + 4)]);
      assert_eq!(index.call_sites(CALLEE), [CALLER]);
      assert_eq!(index.loads_of(DATA..DATA + 1), [(CALLER + 4, DATA)]);
      assert_eq!(index.literal(GREETING.as_bytes()).starts(), [CALLER]);
      assert!(index.func(CALLER + 4).is_err() && index.function(CODE).is_none());
   }

   #[test]
   fn a_callee_that_only_returns_is_left_out() {
      let image = image();
      let index = Index::new(&image, Isa::Aarch64);
      let caller = index.func(CALLER).unwrap();
      assert!(caller.calls().is_empty());
      let [whole, flat] = [caller.steps(), caller.flat_steps()].map(|steps| {
         let ops = steps.into_iter().map(|step| step.op);
         ops.collect::<Vec<_>>()
      });
      assert_eq!(whole[0], Op::Call(CALLEE));
      assert_eq!(whole[1..3], flat[..2]);
      assert_eq!(flat[1], Op::Ret);
   }

   #[test]
   fn a_shared_index_is_the_same_on_the_other_side() {
      let image = leaked(image());
      let index = leaked(Index::new(image, Isa::Aarch64));
      let parts = leaked(index.share()).parts();
      let copy = unsafe { Index::from_parts(image, Isa::Aarch64, parts) }.unwrap();
      assert_eq!((copy.base, &copy.functions), (index.base, &index.functions));
      assert_eq!(copy.tables().calls, index.tables().calls);
      assert_eq!(copy.tables().addrs, index.tables().addrs);
      let [text] = copy.strs() else {
         panic!("{} texts instead of one", copy.strs().len());
      };
      assert_eq!((text.slot, text.ptr), (DATA, index.strs()[0].ptr));
      assert_eq!(copy.str_of(*text), GREETING);
   }

   #[test]
   fn a_foreign_index_is_refused() {
      let image = leaked(image());
      let parts = *leaked(leaked(Index::new(image, Isa::Aarch64)).share()).parts();
      let version = PARTS_VERSION + 1;
      for foreign in [Parts { version, ..parts }, Parts {
         base: DATA,
         ..parts
      }] {
         let copy = unsafe { Index::from_parts(image, Isa::Aarch64, leaked(foreign)) };
         assert!(copy.is_err());
      }
   }
}
