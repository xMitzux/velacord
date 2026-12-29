use velacord_sdk::{
   Tree,
   data::{
      Kind,
      MEDIA_HIDDEN,
      Sweep,
   },
};

use crate::versions::written_at;

const EXTRA_WEIGHT: [&str; 15] = [
   "activity",
   "application",
   "avatar_decoration_data",
   "call",
   "clan",
   "collectibles",
   "components",
   "display_name_styles",
   "interaction",
   "interaction_metadata",
   "member",
   "primary_guild",
   "reactions",
   "resolved",
   "thread",
];
pub const FILES: &str = "attachments";
const MEDIA: [&str; 2] = [FILES, "embeds"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct About {
   pub id:     Option<u64>,
   pub author: u64,
   pub bot:    bool,
}

fn describe(copy: &Tree) -> Option<About> {
   copy.text("timestamp")?;
   let author = copy.at("author")?;
   Some(About {
      id:     copy.id("id"),
      author: author.id("id")?,
      bot:    author.truth("bot").unwrap_or(false),
   })
}

pub fn about(copy: &str) -> Option<About> {
   describe(&Tree::parse(copy)?)
}

pub fn hides_media(message: &Tree) -> bool {
   message.at(MEDIA_HIDDEN).is_some()
}

pub fn of(message: &Tree, before: Option<&str>) -> Option<String> {
   let hidden = hides_media(message);
   let copy = match before.and_then(Tree::parse) {
      Some(copy) => {
         for (key, value) in message.entries() {
            if !(hidden && (key == MEDIA_HIDDEN || MEDIA.contains(&key.as_str()))) {
               copy.change(&key, &value.json(false));
            }
         }
         copy
      },
      None => {
         let copy = message.copy()?;
         if hidden {
            copy.leave_out(MEDIA_HIDDEN);
            for key in MEDIA {
               copy.change(key, "[]");
            }
         }
         copy
      },
   };
   copy.sweep(&EXTRA_WEIGHT.map(str::to_owned), Sweep::Remove, None);
   describe(&copy)?;
   Some(copy.json(false))
}

pub fn is_newer(id: u64, fresh: &str, known: &str) -> bool {
   written_at(id, fresh) > written_at(id, known)
}

pub fn files_in(copy: &str, wanted: &[u64]) -> Vec<Tree> {
   Tree::parse(copy)
      .and_then(|copy| copy.at(FILES))
      .map(|files| files.items())
      .unwrap_or_default()
      .into_iter()
      .filter(|file| file.id("id").is_some_and(|id| wanted.contains(&id)))
      .collect()
}

pub fn add_files(message: &Tree, files: &[Tree]) -> bool {
   let there = message
      .at(FILES)
      .filter(|there| there.sort() == Kind::List)
      .map(|there| there.items())
      .unwrap_or_default();
   let all = there
      .iter()
      .chain(files)
      .map(|it| it.json(false))
      .collect::<Vec<_>>();
   message.change(FILES, &format!("[{}]", all.join(",")))
}
