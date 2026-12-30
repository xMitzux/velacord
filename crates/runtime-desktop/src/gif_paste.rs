use std::{
   panic,
   slice,
   str,
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::gif_picker;

use crate::{
   composer::input,
   detour::Original,
   discord::VecParts,
   located::{
      self,
      LazyMap,
   },
   switches::Flag,
};

type SendCall =
   unsafe extern "C" fn(usize, usize, *const VecParts, usize, usize, usize, usize, usize);

const LONGEST_LINK: usize = 4 << 10;

static SEND: Original<SendCall> = Original::new();
static INTO_BOX: Flag = Flag::off();

pub fn install(image: &Image<'static>, ix: &LazyMap<'_>) {
   match located::get("gif_picker::sends_gif", || gif_picker::sends_gif(ix)) {
      Ok(place) => {
         if unsafe { SEND.at_entry(image, place, picked, "gif send") } {
            log::info!("gif paste: following what is sent at {place:#x}");
         }
      },
      Err(err) => log::warn!("trouble with pasting a gif: {err}"),
   }
}

pub fn ready() -> bool {
   input::located() && SEND.is_hooked()
}

pub fn enable(on: bool) {
   INTO_BOX.turn(on);
}

unsafe fn link_in(text: Option<&VecParts>) -> Option<&str> {
   let text = text.filter(|text| !text.ptr.is_null() && text.len <= text.cap.min(LONGEST_LINK))?;
   let link = str::from_utf8(unsafe { slice::from_raw_parts(text.ptr, text.len) }).ok()?;
   link.starts_with("https://").then_some(link)
}

unsafe fn into_message_box(text: *const VecParts) -> bool {
   let Some(link) = (unsafe { link_in(text.as_ref()) }) else {
      log::warn!("gif paste: there was no link at that place");
      return false;
   };
   let channel = input::channel_on_screen();
   if let Some(channel) = channel {
      input::queue(channel, &format!("{link} "));
   }
   channel.is_some()
}

unsafe extern "C" fn picked(
   pane: usize,
   b: usize,
   link: *const VecParts,
   d: usize,
   e: usize,
   f: usize,
   g: usize,
   h: usize,
) {
   let send = SEND.function();
   let kept = INTO_BOX.is_on()
      && panic::catch_unwind(|| unsafe { into_message_box(link) }).unwrap_or(false);
   if !kept {
      unsafe { send(pane, b, link, d, e, f, g, h) }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn raw(text: &mut [u8], cap: usize) -> VecParts {
      VecParts {
         cap,
         ptr: text.as_mut_ptr(),
         len: text.len(),
      }
   }

   #[test]
   fn only_a_whole_https_link_counts() {
      let mut link = b"https://example.com/cat.gif".to_vec();
      let mut other = b"http://example.com".to_vec();
      unsafe {
         assert_eq!(
            link_in(Some(&raw(&mut link, 64))),
            Some("https://example.com/cat.gif")
         );
         assert_eq!(link_in(Some(&raw(&mut link, 3))), None);
         assert_eq!(link_in(Some(&raw(&mut other, 64))), None);
         assert_eq!(link_in(None), None);
      }
   }
}
