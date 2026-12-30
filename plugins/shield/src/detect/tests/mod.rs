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
pub const NOVEMBER_23: i64 = 1_795_392_000_000;
pub const DECEMBER_2: i64 = 1_796_169_600_000;
