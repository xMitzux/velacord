pub const ONE_DAY: u64 = 86_400_000;
pub const LIST_CAP: usize = 200;

pub const RED: u32 = 0x00F2_3F43;
pub const YELLOW: u32 = 0x00F0_B232;
pub const GREEN: u32 = 0x0057_F287;
pub const BLUE: u32 = 0x005B_8DEF;
pub const VIOLET: u32 = 0x007C_5CF6;
pub const GREY: u32 = 0x0094_9BA4;

pub fn plural(count: usize, one: &str, many: &str) -> String {
   if count == 1 {
      format!("1 {one}")
   } else {
      format!("{count} {many}")
   }
}

pub fn shorten(text: &str, most: usize) -> String {
   let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
   match flat.char_indices().nth(most) {
      Some((cut, _)) => format!("{}…", flat[..cut].trim_end()),
      None => flat,
   }
}

pub fn more_line(hidden: usize) -> String {
   format!("and {hidden} more")
}
