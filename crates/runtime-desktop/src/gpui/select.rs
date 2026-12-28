use std::{
   ffi::c_void,
   ptr,
   sync::OnceLock,
};

use phoenix_sigs::{
   layout,
   locate::{
      select::{
         self,
         Select,
      },
      settings::Push,
   },
};

use super::{
   raw::{
      Handler,
      RawAnyElement,
      RcFnVtbl,
      Scratch,
      SharedString,
      intern_str,
   },
   toolkit::{
      Make2,
      Make3,
      Toolkit,
      Widget,
      host_alloc,
      toolkit,
   },
};
use crate::{
   detour::function_at,
   host::Parts,
   located::{
      LazyIndex,
      get,
   },
};

pub(super) type Raw = Scratch<{ layout::SCRATCH_CAP }>;
type SetFn = Make2<Raw, *mut Raw, *mut Parts>;

const NO_TEXT: Parts = Parts {
   cap: usize::MAX,
   ptr: 0,
   len: 0,
};

static SELECT: OnceLock<Select> = OnceLock::new();

pub fn locate_select(ix: &LazyIndex<'_>) {
   let widget = Widget {
      name:     "Select",
      without:  "selects stay Velacord's",
      size:     |found: &Select| found.element.bytes.max(found.option.bytes),
      builders: |found| {
         vec![
            &mut found.element.make,
            &mut found.fill,
            &mut found.choose,
            &mut found.element.finish,
            &mut found.option.make,
         ]
      },
   };
   let found = get("select::select", || select::select(ix));
   widget.keep(&SELECT, found.map(Some));
}

pub(super) fn owned_text(text: &str) -> Option<Parts> {
   if text.is_empty() {
      return Some(Parts::empty(1));
   }
   let block = host_alloc(text.len(), 1)?;
   unsafe { ptr::copy_nonoverlapping(text.as_ptr(), block, text.len()) };
   Some(Parts {
      cap: text.len(),
      ptr: block.expose_provenance(),
      len: text.len(),
   })
}

pub(super) fn finished(kit: &Toolkit, finish: usize, mut raw: Raw) -> RawAnyElement {
   let finish: Make2<RawAnyElement, *mut Raw, *const c_void> = function_at(finish);
   RawAnyElement::built(|out| unsafe { finish(out, &raw mut raw, kit.caller()) })
}

unsafe fn add_option(found: &Select, list: &mut Parts, option: &mut Raw) {
   match found.push {
      Push::Call(push) => {
         let push: unsafe extern "C" fn(*mut Parts, *mut Raw) = function_at(push);
         unsafe { push(list, option) };
      },
      Push::Inline { grow } => {
         let grow: unsafe extern "C" fn(*mut Parts) = function_at(grow);
         unsafe {
            if list.len == list.cap {
               grow(list);
            }
            let free = list.start().add(list.len * found.option.bytes);
            ptr::copy_nonoverlapping(option.as_ptr(), free, found.option.bytes);
         }
         list.len += 1;
      },
   }
}

pub fn native_select(
   id: &str,
   labels: &[&str],
   chosen: Option<usize>,
   on_change: *const RcFnVtbl,
   value: u64,
) -> Option<RawAnyElement> {
   let (kit, found) = (toolkit()?, SELECT.get()?);
   let new_option: Make3<Raw, *const u8, usize, *mut SharedString> = function_at(found.option.make);
   let new: Make2<Raw, *const u8, usize> = function_at(found.element.make);
   let [set_options, set_value] = [found.fill, found.choose].map(function_at::<SetFn>);

   let mut options = Parts::empty(align_of::<u64>());
   for (at, label) in labels.iter().enumerate() {
      let key = intern_str(&at.to_string());
      let mut label = SharedString::from_str(label);
      let mut option =
         Raw::built(|out| unsafe { new_option(out, key.as_ptr(), key.len(), &raw mut label) });
      unsafe { add_option(found, &mut options, &mut option) };
   }
   let mut chosen = match chosen {
      Some(at) => owned_text(&at.to_string())?,
      None => NO_TEXT,
   };
   let id = intern_str(id);
   let mut select = Raw::built(|out| unsafe { new(out, id.as_ptr(), id.len()) });
   let mut select =
      Raw::built(|out| unsafe { set_options(out, &raw mut select, &raw mut options) });
   let mut select = Raw::built(|out| unsafe { set_value(out, &raw mut select, &raw mut chosen) });
   select.put(found.changed, Handler::new(kit, on_change, value));
   Some(finished(kit, found.element.finish, select))
}
