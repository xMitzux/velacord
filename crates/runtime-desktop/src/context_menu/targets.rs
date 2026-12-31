use std::{
   cell::Cell,
   ffi::c_void,
   sync::OnceLock,
};

use phoenix_hook::image::Image;
use phoenix_runtime::WhereInMenu;
use phoenix_sigs::{
   Found,
   locate::menu::{
      ItemMenu,
      TargetMenu,
   },
};

use super::{
   entries::{
      Target,
      is_used,
   },
   native::append_rows,
   plain::{
      Plain,
      SERVERS,
      answer_picks,
   },
};
use crate::{
   detour::{
      Original,
      guarded,
   },
   host::Parts,
   located::{
      LazyMap,
      OrWarn as _,
      TARGET_MENUS,
   },
};

type BuildMenuCall =
   unsafe extern "C" fn(*mut c_void, u64, usize, usize, u64, u64, u64, u64) -> *mut c_void;
type RowsCall =
   unsafe extern "C" fn(*mut c_void, *mut Parts, usize, usize, u64, u64, u64, u64) -> *mut c_void;

struct Hooked {
   name:   &'static str,
   menu:   WhereInMenu,
   build:  Original<BuildMenuCall>,
   place:  OnceLock<(usize, usize)>,
   rows:   Original<RowsCall>,
   plain:  OnceLock<Plain>,
   detour: (BuildMenuCall, RowsCall),
}

impl Hooked {
   const fn new(name: &'static str, menu: WhereInMenu, detour: (BuildMenuCall, RowsCall)) -> Self {
      Self {
         name,
         menu,
         build: Original::new(),
         place: OnceLock::new(),
         rows: Original::new(),
         plain: OnceLock::new(),
         detour,
      }
   }
}

const CAMERA: usize = 4;

static HOOKED: [Hooked; 5] = [
   Hooked::new("person", WhereInMenu::User, (built::<0>, rows::<0>)),
   Hooked::new("channel", WhereInMenu::Channel, (built::<1>, rows::<1>)),
   Hooked::new("server", WhereInMenu::Guild, (built::<2>, rows::<2>)),
   Hooked::new("group", WhereInMenu::Channel, (built::<3>, rows::<3>)),
   Hooked::new(
      "camera",
      WhereInMenu::Camera,
      (built::<CAMERA>, rows::<CAMERA>),
   ),
];

thread_local! {
   static BUILDING: Cell<Option<(usize, Target)>> = const { Cell::new(None) };
}

pub(super) fn is_hooked(menu: WhereInMenu) -> bool {
   HOOKED
      .iter()
      .any(|hooked| hooked.menu == menu && hooked.build.is_hooked())
}

pub(super) fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   let Some(found) = TARGET_MENUS
      .get(ix)
      .or_warn("menus", "nothing on people or channels")
   else {
      return;
   };
   let found = [found.user, found.channel, found.guild, found.group];
   let menus: Vec<Option<TargetMenu>> = HOOKED
      .iter()
      .zip(found)
      .map(|(hooked, menu)| usable(hooked.name, menu))
      .collect();
   let mut rows_at = [None; 4];
   for (at, menu) in menus.iter().enumerate() {
      let Some(menu) = menu else {
         continue;
      };
      let same = menus
         .iter()
         .position(|other| other.is_some_and(|other| other.rows == menu.rows));
      let first = same.unwrap_or(at);
      if first == at {
         rows_at[at] = hook_rows(image, at, menu.rows, menu.plain).then_some(at);
      }
      if let Some(rows_at) = rows_at[first] {
         hook_build(image, at, menu, rows_at);
      }
   }
}

pub(super) fn install_camera(image: &Image<'static>, menu: &TargetMenu) {
   if hook_rows(image, CAMERA, menu.rows, None) {
      hook_build(image, CAMERA, menu, CAMERA);
   }
}

fn usable(name: &str, found: Found<TargetMenu>) -> Option<TargetMenu> {
   found
      .inspect_err(|err| log::warn!("menus: nothing on the {name} menu: {err}"))
      .ok()
}

fn hook_rows(image: &Image<'static>, at: usize, step: usize, plain: Option<ItemMenu>) -> bool {
   let hooked = &HOOKED[at];
   if let Some(items) = plain {
      let plain = Plain::new(&items).or_warn("menus", "no rows on servers");
      let answered = |_: &Plain| answer_picks::<SERVERS>(image, items.pick.func, items.pick.action);
      let Some(plain) = plain.filter(answered) else {
         return false;
      };
      hooked.plain.get_or_init(|| plain);
   }
   let what = format!("menus: can't follow the rows of the {} menu", hooked.name);
   unsafe { hooked.rows.at_builder(image, step, hooked.detour.1, &what) }
}

fn hook_build(image: &Image<'static>, at: usize, menu: &TargetMenu, rows_at: usize) {
   let hooked = &HOOKED[at];
   hooked.place.get_or_init(|| (rows_at, menu.id_from));
   let name = hooked.name;
   let what = format!("menus: can't follow the {name} menu");
   if unsafe {
      hooked
         .build
         .at_builder(image, menu.build, hooked.detour.0, &what)
   } {
      log::info!("menus: following the {name} menu at {:#x}", menu.build);
   }
}

unsafe extern "C" fn built<const AT: usize>(
   out: *mut c_void,
   a1: u64,
   a2: usize,
   a3: usize,
   s0: u64,
   s1: u64,
   s2: u64,
   s3: u64,
) -> *mut c_void {
   let hooked = &HOOKED[AT];
   let building = hooked.place.get().filter(|_| is_used(hooked.menu));
   let building = building.map(|&(rows_at, id_arg)| {
      let target = if AT == CAMERA {
         Target::place(hooked.menu)
      } else {
         let id = match id_arg {
            1 => a2 as u64,
            2 => a3 as u64,
            _ => a1,
         };
         Target::new(hooked.menu, id)
      };
      (rows_at, target)
   });
   let before = BUILDING.replace(building);
   let made = unsafe { hooked.build.function()(out, a1, a2, a3, s0, s1, s2, s3) };
   BUILDING.set(before);
   made
}

unsafe extern "C" fn rows<const AT: usize>(
   out: *mut c_void,
   list: *mut Parts,
   a2: usize,
   a3: usize,
   s0: u64,
   s1: u64,
   s2: u64,
   s3: u64,
) -> *mut c_void {
   let hooked = &HOOKED[AT];
   let building = BUILDING
      .get()
      .filter(|(rows_at, _)| *rows_at == AT && !list.is_null());
   if let Some((_, target)) = building {
      BUILDING.set(None);
      match hooked.plain.get() {
         Some(plain) => {
            guarded(|| unsafe { plain.add(list, target) });
         },
         None => unsafe { append_rows(list, target) },
      }
   }
   unsafe { hooked.rows.function()(out, list, a2, a3, s0, s1, s2, s3) }
}
