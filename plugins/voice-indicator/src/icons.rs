use base64::{
   Engine,
   prelude::BASE64_STANDARD,
};
use velacord_sdk::marks::{
   Art,
   Piece,
   Symbol,
};

use crate::voices::Sound;

const GREEN: u32 = 0xFF23_A55A;
const RED: u32 = 0xFFF2_3F43;

const SPEAKER: &str = "\u{1F50A}";
const STRUCK: &str = "\u{1F507}";

const SPEAKER_PNG: &[u8] = include_bytes!("asset/speaker.png");
const MUTED_PNG: &[u8] = include_bytes!("asset/muted.png");
const DEAFENED_PNG: &[u8] = include_bytes!("asset/deafened.png");

const SPEAKER_SVG: &str = concat!(
   r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-3 -3 30 30">"##,
   r##"<path fill="#fff" d="M3.5 8.8h3L11 4.600a1 1 0 0 1 1.700.730v13.340a1 1 0 0 1-1.700.730L6.500 15.200h-3a1.500 1.500 0 0 1-1.500-1.500v-3.400a1.500 1.500 0 0 1 1.500-1.500z"/>"##,
   r##"<path fill="none" stroke="#fff" stroke-width="2.2" stroke-linecap="round" d="M16 9a4.200 4.200 0 0 1 0 6M18.600 5.400a9.200 9.200 0 0 1 0 13.200"/>"##,
   "</svg>"
);

const MUTED_SVG: &str = concat!(
   r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-3 -3 30 30">"##,
   r##"<path fill="#fff" d="M8.510 5.260A3.500 3.500 0 0 1 15.500 5.500v5a3.500 3.500 0 0 1-.31 1.440z"/>"##,
   r##"<path fill="none" stroke="#fff" stroke-width="2.2" stroke-linecap="round" d="M19 11a7 7 0 0 1-.56 2.740M13.380 17.860A7 7 0 0 1 5 11M12 18v3.500M8.500 21.500h7M3 3l18 18"/>"##,
   "</svg>"
);

const DEAFENED_SVG: &str = concat!(
   r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-3 -3 30 30">"##,
   r##"<path fill="none" stroke="#fff" stroke-width="2.6" stroke-linecap="round" d="M3.800 16v-3.300a8.200 8.200 0 0 1 .67-3.240M9.700 4.830A8.200 8.200 0 0 1 20.200 12.700V16"/>"##,
   r##"<path fill="none" stroke="#fff" stroke-width="2.2" stroke-linecap="round" d="M3 3l18 18"/>"##,
   r##"<rect x="2.500" y="12.800" width="6" height="8.700" rx="2" fill="#fff"/>"##,
   r##"<rect x="15.500" y="12.800" width="6" height="8.700" rx="2" fill="#fff"/>"##,
   "</svg>"
);

struct Drawing {
   text:  &'static str,
   color: u32,
   svg:   &'static str,
   png:   String,
}

impl Drawing {
   fn new(text: &'static str, color: u32, svg: &'static str, png: &[u8], tip: &str) -> Self {
      Self {
         text,
         color,
         svg,
         png: format!(
            "data:image/png;base64,{}#velacord-tip={tip}",
            BASE64_STANDARD.encode(png)
         ),
      }
   }

   fn piece(&self) -> Piece {
      Piece {
         text:    self.text.to_owned(),
         color:   Some(self.color),
         symbols: vec![Symbol {
            art:   Art::Still(self.svg.to_owned()),
            color: Some(self.color),
            link:  Some(self.png.clone()),
         }],
      }
   }
}

pub struct Drawings {
   open:     Drawing,
   muted:    Drawing,
   deafened: Drawing,
}

impl Drawings {
   pub fn new() -> Self {
      Self {
         open:     Drawing::new(SPEAKER, GREEN, SPEAKER_SVG, SPEAKER_PNG, "In voice"),
         muted:    Drawing::new(STRUCK, RED, MUTED_SVG, MUTED_PNG, "In voice, muted"),
         deafened: Drawing::new(
            STRUCK,
            RED,
            DEAFENED_SVG,
            DEAFENED_PNG,
            "In voice, deafened",
         ),
      }
   }

   pub fn piece(&self, sound: Sound) -> Piece {
      match sound {
         Sound::Open => self.open.piece(),
         Sound::Muted => self.muted.piece(),
         Sound::Deafened => self.deafened.piece(),
      }
   }
}
