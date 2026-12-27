use super::objc::{
   Id,
   NOTHING,
   Sel,
   class,
   object_with,
   selector,
   string,
   tell,
};
use crate::tray::{
   self,
   Entry,
   MENU,
};

const NAME: &str = "Velacord";
const SYMBOL: &str = "sparkles";
const AS_WIDE_AS_NEEDED: f64 = -1.0;
const CLICKED: &std::ffi::CStr = c"velacordTray:";

extern "C" fn clicked(_this: Id, _name: Sel, item: Id) {
   let number = unsafe { tell!(item, c"tag"; isize) };
   if let Ok(at) = usize::try_from(number) {
      crate::in_background("velacord-tray", move || tray::choose(at));
   }
}

pub fn start() {
   unsafe {
      let bar = tell!(class(c"NSStatusBar"), c"systemStatusBar"; Id);
      let listener = object_with(c"VelacordTrayTarget", CLICKED, clicked);
      if bar.is_null() || listener.is_null() {
         log::info!("tray: AppKit is not available");
         return;
      }
      let place = tell!(bar, c"statusItemWithLength:", AS_WIDE_AS_NEEDED => f64; Id);
      let place = tell!(place, c"retain"; Id);
      name_button(tell!(place, c"button"; Id));
      tell!(place, c"setMenu:", menu(listener) => Id; ());
   }
}

unsafe fn name_button(button: Id) {
   let name = string(NAME);
   unsafe {
      let symbol = tell!(
         class(c"NSImage"),
         c"imageWithSystemSymbolName:accessibilityDescription:",
         string(SYMBOL) => Id,
         name => Id;
         Id
      );
      if symbol == NOTHING {
         tell!(button, c"setTitle:", name => Id; ());
      } else {
         tell!(button, c"setImage:", symbol => Id; ());
      }
      tell!(button, c"setToolTip:", name => Id; ());
   }
}

unsafe fn menu(listener: Id) -> Id {
   unsafe {
      let menu = tell!(class(c"NSMenu"), c"alloc"; Id);
      let menu = tell!(menu, c"initWithTitle:", string(NAME) => Id; Id);
      for (at, entry) in MENU.into_iter().enumerate() {
         let item = match entry {
            None => tell!(class(c"NSMenuItem"), c"separatorItem"; Id),
            Some((entry, label)) => {
               let key = if entry == Entry::DevTools { "X" } else { "" };
               let item = tell!(
                  tell!(class(c"NSMenuItem"), c"alloc"; Id),
                  c"initWithTitle:action:keyEquivalent:",
                  string(label) => Id,
                  selector(CLICKED) => Sel,
                  string(key) => Id;
                  Id
               );
               tell!(item, c"setTarget:", listener => Id; ());
               tell!(item, c"setTag:", at.cast_signed() => isize; ());
               item
            },
         };
         tell!(menu, c"addItem:", item => Id; ());
      }
      menu
   }
}
