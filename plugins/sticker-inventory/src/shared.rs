use velacord_sdk::clock;

pub const LIST_CAP: usize = 200;

pub const RED: u32 = 0x00F2_3F43;
pub const BLUE: u32 = 0x005B_8DEF;
pub const VIOLET: u32 = 0x007C_5CF6;
pub const GREY: u32 = 0x0094_9BA4;

pub fn created_on(id: u64) -> String {
   clock::long_date(clock::made(id))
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
