use std::collections::HashSet;

use velacord_sdk::{
   Tree,
   app::{
      self,
      Level,
   },
   past::{
      self,
      Cell,
   },
};

use crate::chase::Spot;

const ADMINISTRATOR: u64 = 1 << 3;
const VIEW_CHANNEL: u64 = 1 << 10;
const CONNECT: u64 = 1 << 20;
const MOVE_MEMBERS: u64 = 1 << 24;
const ALL: u64 = u64::MAX;
const VOICE: i64 = 2;
const ROLE: i64 = 0;
const MEMBER: i64 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Door {
   Open,
   NotVoice,
   Locked,
   Full,
}

pub struct Room {
   pub name: Option<String>,
   pub door: Door,
}

struct Overwrite {
   id:    u64,
   kind:  i64,
   allow: u64,
   deny:  u64,
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Whole(number) => Some(number.to_string()),
      _ => None,
   }
   .filter(|text| !text.is_empty())
}

fn cell_number<T: std::str::FromStr>(cell: Option<&Cell>) -> Option<T> {
   cell_text(cell)?.trim().parse().ok()
}

fn cell_list(cell: Option<&Cell>) -> Vec<Tree> {
   cell_text(cell)
      .and_then(|text| Tree::parse(&text))
      .map(|list| list.items())
      .unwrap_or_default()
}

fn number(value: Option<Tree>) -> Option<u64> {
   let value = value?;
   value
      .as_text()
      .and_then(|text| text.trim().parse().ok())
      .or_else(|| value.as_id())
}

async fn first_row(query: &str, key: String) -> Option<Vec<Cell>> {
   match past::ask(query.to_owned(), vec![key]).await {
      Ok(found) => found.rows.into_iter().next(),
      Err(err) => {
         app::log(Level::Debug, &format!("reading the cache: {err}"));
         None
      },
   }
}

pub async fn user_name(user: u64) -> Option<String> {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), \
       json_extract(CAST(v AS TEXT), '$.username') FROM users WHERE k = ? LIMIT 1",
      format!("{user:020}"),
   )
   .await?;
   cell_text(row.first()).or_else(|| cell_text(row.get(1)))
}

async fn server_bits(guild: u64, me: u64) -> Option<(u64, HashSet<u64>)> {
   let server = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.properties.owner_id'), \
       json_extract(CAST(v AS TEXT), '$.roles') FROM guilds WHERE k = ? LIMIT 1",
      format!("{guild:020}"),
   )
   .await?;
   if cell_number(server.first()) == Some(me) {
      return Some((ALL, HashSet::new()));
   }
   let member = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.roles') FROM members WHERE k = ? LIMIT 1",
      format!("{guild:020}:{me:020}"),
   )
   .await?;
   let mine = cell_list(member.first())
      .into_iter()
      .filter_map(|role| number(Some(role)))
      .chain([guild])
      .collect::<HashSet<_>>();
   let roles = cell_list(server.get(1));
   if roles.is_empty() {
      return None;
   }
   let bits = roles
      .iter()
      .filter(|role| number(role.at("id")).is_some_and(|id| mine.contains(&id)))
      .filter_map(|role| number(role.at("permissions")))
      .fold(0, |bits, role| bits | role);
   Some((bits, mine))
}

fn overwrite(value: &Tree) -> Option<Overwrite> {
   Some(Overwrite {
      id:    number(value.at("id"))?,
      kind:  value.whole("type").unwrap_or(ROLE),
      allow: number(value.at("allow")).unwrap_or(0),
      deny:  number(value.at("deny")).unwrap_or(0),
   })
}

fn in_channel(
   bits: u64,
   guild: u64,
   me: u64,
   mine: &HashSet<u64>,
   overwrites: &[Overwrite],
) -> u64 {
   if bits & ADMINISTRATOR != 0 {
      return ALL;
   }
   let apply = |bits: u64, wanted: &dyn Fn(&Overwrite) -> bool| {
      let (allow, deny) = overwrites
         .iter()
         .filter(|overwrite| wanted(overwrite))
         .fold((0, 0), |(allow, deny), overwrite| {
            (allow | overwrite.allow, deny | overwrite.deny)
         });
      (bits & !deny) | allow
   };
   let bits = apply(bits, &|overwrite| {
      overwrite.kind == ROLE && overwrite.id == guild
   });
   let bits = apply(bits, &|overwrite| {
      overwrite.kind == ROLE && overwrite.id != guild && mine.contains(&overwrite.id)
   });
   apply(bits, &|overwrite| {
      overwrite.kind == MEMBER && overwrite.id == me
   })
}

fn door(kind: Option<i64>, bits: Option<u64>, limit: usize, inside: usize) -> Door {
   if kind.is_some_and(|kind| kind != VOICE) {
      return Door::NotVoice;
   }
   let may = |wanted: u64| bits.is_none_or(|bits| bits & wanted == wanted);
   if !may(VIEW_CHANNEL | CONNECT) {
      return Door::Locked;
   }
   if limit > 0 && inside >= limit && !may(MOVE_MEMBERS) {
      return Door::Full;
   }
   Door::Open
}

pub async fn room(spot: Spot, me: u64, inside: usize) -> Room {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.name'), json_extract(CAST(v AS TEXT), '$.type'), \
       json_extract(CAST(v AS TEXT), '$.user_limit'), \
       json_extract(CAST(v AS TEXT), '$.permission_overwrites') FROM channels WHERE k LIKE ? LIMIT 1",
      format!("%:{:020}", spot.channel),
   )
   .await;
   let (Some(row), Some(guild)) = (row, spot.guild) else {
      return Room {
         name: None,
         door: Door::Open,
      };
   };
   let overwrites = cell_list(row.get(3))
      .iter()
      .filter_map(overwrite)
      .collect::<Vec<_>>();
   let bits = server_bits(guild, me)
      .await
      .map(|(bits, mine)| in_channel(bits, guild, me, &mine, &overwrites));
   Room {
      name: cell_text(row.first()),
      door: door(
         cell_number(row.get(1)),
         bits,
         cell_number(row.get(2)).unwrap_or(0),
         inside,
      ),
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   const GUILD: u64 = 100;
   const ME: u64 = 1;
   const ENTER: u64 = VIEW_CHANNEL | CONNECT;

   fn rule(id: u64, kind: i64, allow: u64, deny: u64) -> Overwrite {
      Overwrite {
         id,
         kind,
         allow,
         deny,
      }
   }

   #[test]
   fn channel_rules_apply_in_discords_order() {
      let mine = HashSet::from([GUILD, 7]);
      let bits = |rules: &[Overwrite]| in_channel(ENTER, GUILD, ME, &mine, rules) & ENTER;
      assert_eq!(bits(&[]), ENTER);
      assert_eq!(bits(&[rule(GUILD, ROLE, 0, CONNECT)]), VIEW_CHANNEL);
      assert_eq!(
         bits(&[rule(7, ROLE, CONNECT, 0), rule(GUILD, ROLE, 0, CONNECT)]),
         ENTER
      );
      assert_eq!(bits(&[rule(8, ROLE, 0, CONNECT)]), ENTER);
      assert_eq!(
         bits(&[rule(ME, MEMBER, 0, CONNECT), rule(7, ROLE, CONNECT, 0)]),
         VIEW_CHANNEL
      );
      assert_eq!(
         in_channel(ADMINISTRATOR, GUILD, ME, &mine, &[rule(
            ME, MEMBER, 0, CONNECT
         )]),
         ALL
      );
   }

   #[test]
   fn only_open_voice_channels_let_you_in() {
      assert_eq!(door(Some(VOICE), Some(ENTER), 0, 9), Door::Open);
      assert_eq!(door(Some(13), Some(ALL), 0, 1), Door::NotVoice);
      assert_eq!(door(Some(VOICE), Some(VIEW_CHANNEL), 0, 1), Door::Locked);
      assert_eq!(door(Some(VOICE), Some(ENTER), 2, 1), Door::Open);
      assert_eq!(door(Some(VOICE), Some(ENTER), 2, 2), Door::Full);
      assert_eq!(door(Some(VOICE), Some(ALL), 2, 2), Door::Open);
      assert_eq!(door(None, None, 0, 1), Door::Open);
   }
}
