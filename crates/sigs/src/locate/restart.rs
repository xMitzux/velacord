use phoenix_hook::image::Image;

use crate::{
   Found,
   pick::Pick,
};

const INDENT: &str = "\n            ";
const FIRST_LINE: &str = "$pidToWaitFor = $env:ZED_RESTART_PID\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RestartVars {
   Zed,
   Gpui,
}

impl RestartVars {
   pub const SHIPPED: &str = "ZED_RESTART_";

   #[must_use]
   pub const fn prefix(self) -> &'static str {
      if matches!(self, Self::Gpui) {
         "GPUI_RESTART_"
      } else {
         Self::SHIPPED
      }
   }

   #[must_use]
   pub fn named(self, script: &str) -> String {
      script.replace(Self::SHIPPED, self.prefix())
   }

   #[must_use]
   pub const fn script_len(self) -> usize {
      match self {
         Self::Zed => 921,
         Self::Gpui => 927,
      }
   }

   const fn script_print(self) -> u64 {
      match self {
         Self::Zed => 0x74BD_5EEB_13A2_011E,
         Self::Gpui => 0x6008_974D_CB10_208E,
      }
   }

   fn is_script(self, text: &[u8]) -> bool {
      text.len() == self.script_len() && print_of(text) == self.script_print()
   }
}

fn print_of(text: &[u8]) -> u64 {
   text.iter().fold(0xCBF2_9CE4_8422_2325, |print, byte| {
      (print ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01B3)
   })
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ScriptForRestart {
   pub at:   usize,
   pub len:  usize,
   pub vars: RestartVars,
}

pub fn script_on_windows(image: &Image<'_>) -> Found<ScriptForRestart> {
   let found = [RestartVars::Zed, RestartVars::Gpui]
      .into_iter()
      .flat_map(|vars| {
         let len = vars.script_len();
         let first_line = [INDENT, &*vars.named(FIRST_LINE)].concat();
         let places = image.search_data(first_line.as_bytes()).into_iter();
         places
            .filter(move |&at| image.read(at, len).is_some_and(|text| vars.is_script(text)))
            .map(move |at| ScriptForRestart { at, len, vars })
      });
   found.single("the script Windows restarts with")
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn prints_match_known_values() {
      assert_eq!(print_of(b""), 0xCBF2_9CE4_8422_2325);
      assert_eq!(print_of(b"a"), 0xAF63_DC4C_8601_EC8C);
      assert_eq!(print_of(b"foobar"), 0x8594_4171_F739_67E8);
   }

   #[test]
   fn another_text_of_the_same_length_is_no_script() {
      for vars in [RestartVars::Zed, RestartVars::Gpui] {
         let text = vec![b' '; vars.script_len()];
         assert!(!vars.is_script(&text));
         assert!(!vars.is_script(&text[1..]));
      }
   }
}
