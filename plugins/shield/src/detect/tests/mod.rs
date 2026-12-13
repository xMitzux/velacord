mod archive;
mod documents;
mod extra;
mod files;
mod invites;
mod links;
mod rules;
mod scam_list;
mod token;

pub fn unsplit(text: &str) -> String {
   text.replace('·', "")
}

pub const DAY: i64 = 24 * 60 * 60 * 1000;

pub fn utc(year: i64, month: i64, day: i64) -> i64 {
   let (year, month) = if month <= 2 {
      (year - 1, month + 12)
   } else {
      (year, month)
   };
   let era = year.div_euclid(400);
   let of_era = year - era * 400;
   let of_year = (153 * (month - 3) + 2) / 5 + day - 1;
   let of_cycle = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
   (era * 146_097 + of_cycle - 719_468) * DAY
}
