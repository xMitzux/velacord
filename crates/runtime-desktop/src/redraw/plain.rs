use crate::accessories::redraw_all_windows;

pub enum Target {
   Messages,
   Overlays,
   ServerRail,
   Settings,
}

pub fn redraw_somehow(_targets: &[Target]) {
   redraw_all_windows();
}

pub fn invalidate_composers_or_fallback() {
   redraw_all_windows();
}
