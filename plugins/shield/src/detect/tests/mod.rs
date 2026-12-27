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

fn new_year(year: i64) -> i64 {
   let whole = year - 1;
   whole * 365 + whole.div_euclid(4) - whole.div_euclid(100) + whole.div_euclid(400) - 719_162
}

fn month_lengths(year: i64) -> [i64; 12] {
   let february = new_year(year + 1) - new_year(year) - 337;
   [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

pub fn utc(year: i64, month: usize, day: i64) -> i64 {
   let before = month_lengths(year).iter().take(month - 1).sum::<i64>();
   (new_year(year) + before + day - 1) * DAY
}
