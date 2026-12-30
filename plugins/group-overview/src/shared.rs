use velacord_sdk::{
   Tree,
   clock,
   data::Kind,
};

pub const LIST_CAP: usize = 200;

pub const RED: u32 = 0x00F2_3F43;
pub const YELLOW: u32 = 0x00F0_B232;
pub const VIOLET: u32 = 0x007C_5CF6;
pub const GREY: u32 = 0x0094_9BA4;

pub fn created_on(id: u64) -> String {
   clock::long_date(clock::made(id))
}

pub fn plural(count: usize, one: &str, many: &str) -> String {
   if count == 1 {
      format!("1 {one}")
   } else {
      format!("{count} {many}")
   }
}

pub fn more_line(hidden: usize) -> String {
   format!("and {hidden} more")
}

pub fn id_list(text: &str) -> Vec<u64> {
   let Some(list) = Tree::parse(text) else {
      return Vec::new();
   };
   list
      .items()
      .into_iter()
      .filter_map(|item| {
         match item.sort() {
            Kind::Object => item.id("id"),
            _ => Some(item).and_then(|value| value.id("")),
         }
      })
      .collect()
}
