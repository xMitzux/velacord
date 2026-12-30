pub const LIST_CAP: usize = 200;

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
