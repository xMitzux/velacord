use std::{
   cmp::Reverse,
   collections::BTreeMap,
};

use super::{
   EVERYONE,
   names::{
      self,
      ADMINISTRATOR,
      READ_HISTORY,
      VIEW_CHANNELS,
   },
};

const SHOWN_ROLES: usize = 3;
const STILL_ALLOWED: [u32; 2] = [VIEW_CHANNELS, READ_HISTORY];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Role {
   pub id:          u64,
   pub name:        String,
   pub position:    u32,
   pub permissions: u64,
   pub color:       u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
   Role,
   Member,
}

#[derive(Clone, Copy, Debug)]
pub struct Overwrite {
   pub id:     u64,
   pub target: Target,
   pub allow:  u64,
   pub deny:   u64,
}

pub struct Asked<'known> {
   pub server:       u64,
   pub owner:        Option<u64>,
   pub user:         u64,
   pub roles:        &'known [Role],
   pub member_roles: &'known [u64],
   pub overwrites:   &'known [Overwrite],
   pub timeout:      Option<i64>,
   pub now:          i64,
}

pub type Reasons = BTreeMap<u32, String>;

#[derive(Debug, Default)]
pub struct Permissions {
   pub roles:     Vec<String>,
   pub all:       Option<String>,
   pub server:    Reasons,
   pub channel:   Reasons,
   pub denied:    Reasons,
   pub timed_out: bool,
}

struct Change<'reason> {
   mask:   u64,
   reason: &'reason str,
}

fn bits(mask: u64) -> impl Iterator<Item = u32> {
   (0..u64::BITS).filter(move |bit| mask & (1 << bit) != 0)
}

fn collect_first(changes: &[Change<'_>]) -> Reasons {
   let mut first = Reasons::new();
   for change in changes {
      for bit in bits(change.mask) {
         first.entry(bit).or_insert_with(|| change.reason.to_owned());
      }
   }
   first
}

impl Permissions {
   fn step(&mut self, deny: &[Change<'_>], allow: &[Change<'_>]) {
      for (bit, reason) in collect_first(deny) {
         if self.channel.remove(&bit).is_some() {
            self.denied.insert(bit, reason);
         }
      }
      for (bit, reason) in collect_first(allow) {
         if let std::collections::btree_map::Entry::Vacant(place) = self.channel.entry(bit) {
            place.insert(reason);
            self.denied.remove(&bit);
         }
      }
   }

   fn in_channel(&mut self, asked: &Asked<'_>, own_roles: &[&Role]) {
      self.channel = self.server.clone();
      let find = |target: Target, id: u64| {
         asked
            .overwrites
            .iter()
            .find(move |overwrite| overwrite.target == target && overwrite.id == id)
      };

      if let Some(everyone) = find(Target::Role, asked.server) {
         self.step_one(everyone, &format!("overwrite for {EVERYONE}"));
      }

      let of_roles = own_roles
         .iter()
         .filter_map(|role| {
            Some((
               find(Target::Role, role.id)?,
               format!("overwrite for {}", role.name),
            ))
         })
         .collect::<Vec<_>>();
      let changes = |mask: fn(&Overwrite) -> u64| {
         of_roles
            .iter()
            .map(|(overwrite, reason)| {
               Change {
                  mask: mask(overwrite),
                  reason,
               }
            })
            .collect::<Vec<_>>()
      };
      self.step(
         &changes(|overwrite| overwrite.deny),
         &changes(|overwrite| overwrite.allow),
      );

      if let Some(own) = find(Target::Member, asked.user) {
         self.step_one(own, "overwrite for this member");
      }

      if !self.channel.contains_key(&VIEW_CHANNELS) {
         let reason = self
            .denied
            .remove(&VIEW_CHANNELS)
            .unwrap_or_else(|| "not granted".to_owned());
         self.channel.clear();
         self.denied = Reasons::from([(VIEW_CHANNELS, reason)]);
      }
   }

   fn step_one(&mut self, overwrite: &Overwrite, reason: &str) {
      self.step(
         &[Change {
            mask: overwrite.deny,
            reason,
         }],
         &[Change {
            mask: overwrite.allow,
            reason,
         }],
      );
   }

   pub fn summary(&self) -> String {
      let mut roles = self
         .roles
         .iter()
         .take(SHOWN_ROLES)
         .map(String::as_str)
         .collect::<Vec<_>>();
      if roles.is_empty() {
         roles.push(EVERYONE);
      }
      let more = self.roles.len().saturating_sub(SHOWN_ROLES);
      let rest = if more > 0 {
         format!(" · +{more}")
      } else {
         String::new()
      };
      let may = match &self.all {
         Some(all) => all.clone(),
         None => {
            match named(&self.server).count() {
               1 => "1 permission".to_owned(),
               count => format!("{count} permissions"),
            }
         },
      };
      format!("{}{rest} · {may}", roles.join(" · "))
   }
}

pub fn named(reasons: &Reasons) -> impl Iterator<Item = (&'static str, &str)> {
   names::all().filter_map(|(bit, name)| Some((name, reasons.get(&bit)?.as_str())))
}

pub fn work_out(asked: &Asked<'_>) -> Permissions {
   let mut own_roles = asked
      .roles
      .iter()
      .filter(|role| role.id != asked.server && asked.member_roles.contains(&role.id))
      .collect::<Vec<_>>();
   own_roles.sort_by_key(|role| (Reverse(role.position), role.id));

   let everyone = asked
      .roles
      .iter()
      .find(|role| role.id == asked.server)
      .map(|role| {
         Change {
            mask:   role.permissions,
            reason: EVERYONE,
         }
      });
   let from_roles = own_roles.iter().map(|role| {
      Change {
         mask:   role.permissions,
         reason: &role.name,
      }
   });
   let given = everyone.into_iter().chain(from_roles).collect::<Vec<_>>();

   let mut permissions = Permissions {
      roles: own_roles.iter().map(|role| role.name.clone()).collect(),
      server: collect_first(&given),
      ..Permissions::default()
   };
   permissions.all = if asked.owner == Some(asked.user) {
      Some("Server owner".to_owned())
   } else {
      permissions
         .server
         .get(&ADMINISTRATOR)
         .map(|role| format!("Administrator (via {role})"))
   };
   if permissions.all.is_some() {
      return permissions;
   }

   permissions.in_channel(asked, &own_roles);
   permissions.timed_out = asked.timeout.is_some_and(|until| until > asked.now);
   if permissions.timed_out {
      permissions
         .server
         .retain(|bit, _| STILL_ALLOWED.contains(bit));
      permissions
         .channel
         .retain(|bit, _| STILL_ALLOWED.contains(bit));
   }
   permissions
}

#[cfg(test)]
pub mod tests {
   use super::*;

   pub const SERVER: u64 = 1;
   pub const ME: u64 = 50;
   const VIEW: u64 = 1 << VIEW_CHANNELS;
   const SEND: u64 = 1 << 11;
   const HISTORY: u64 = 1 << READ_HISTORY;
   const KICK: u64 = 1 << 1;

   pub fn role(id: u64, name: &str, position: u32, permissions: u64) -> Role {
      Role {
         id,
         name: name.to_owned(),
         position,
         permissions,
         color: 0,
      }
   }

   fn overwrite(target: Target, id: u64, allow: u64, deny: u64) -> Overwrite {
      Overwrite {
         id,
         target,
         allow,
         deny,
      }
   }

   fn roles() -> Vec<Role> {
      vec![
         role(2, "Helper", 1, SEND),
         role(SERVER, "@everyone", 0, VIEW | SEND | HISTORY),
         role(3, "Mod", 5, KICK | SEND),
         role(4, "Boss", 9, 1 << ADMINISTRATOR),
      ]
   }

   pub fn asked<'known>(roles: &'known [Role], overwrites: &'known [Overwrite]) -> Asked<'known> {
      Asked {
         server: SERVER,
         owner: Some(99),
         user: ME,
         roles,
         member_roles: &[2, 3, 77],
         overwrites,
         timeout: None,
         now: 1000,
      }
   }

   fn list(reasons: &Reasons) -> Vec<(u32, &str)> {
      reasons
         .iter()
         .map(|(bit, reason)| (*bit, reason.as_str()))
         .collect()
   }

   #[test]
   fn the_first_role_that_gives_something_is_named() {
      let roles = roles();
      let found = work_out(&asked(&roles, &[]));
      assert_eq!(found.roles, ["Mod", "Helper"]);
      assert_eq!(list(&found.server), [
         (1, "Mod"),
         (10, "@everyone"),
         (11, "@everyone"),
         (16, "@everyone")
      ]);
      assert_eq!(found.server, found.channel);
      assert!(found.denied.is_empty() && !found.timed_out);
   }

   #[test]
   fn owner_and_administrator_may_do_everything() {
      let roles = roles();
      let closed = [overwrite(Target::Member, ME, 0, VIEW)];
      let muted = Asked {
         timeout: Some(2000),
         member_roles: &[4],
         ..asked(&roles, &closed)
      };
      let admin = work_out(&muted);
      assert_eq!(admin.all.as_deref(), Some("Administrator (via Boss)"));
      assert!(admin.denied.is_empty() && !admin.timed_out);
      let owner = work_out(&Asked {
         owner: Some(ME),
         ..muted
      });
      assert_eq!(owner.all.as_deref(), Some("Server owner"));
   }

   #[test]
   fn allow_of_one_role_beats_deny_of_another() {
      let roles = roles();
      let overwrites = [
         overwrite(Target::Role, 3, 0, SEND | KICK),
         overwrite(Target::Role, 2, SEND, 0),
         overwrite(Target::Role, 4, 0, HISTORY),
      ];
      let found = work_out(&asked(&roles, &overwrites));
      assert_eq!(found.channel[&11], "overwrite for Helper");
      assert_eq!(list(&found.denied), [(1, "overwrite for Mod")]);
      assert_eq!(found.channel[&16], "@everyone");
   }

   #[test]
   fn the_own_overwrite_comes_last() {
      let roles = roles();
      let overwrites = [
         overwrite(Target::Member, ME, SEND, HISTORY),
         overwrite(Target::Role, SERVER, 0, SEND),
         overwrite(Target::Role, 2, 1 << 6, 0),
      ];
      let found = work_out(&asked(&roles, &overwrites));
      assert_eq!(found.channel[&11], "overwrite for this member");
      assert_eq!(found.channel[&6], "overwrite for Helper");
      assert_eq!(list(&found.denied), [(16, "overwrite for this member")]);
   }

   #[test]
   fn only_real_changes_count() {
      let roles = roles();
      let overwrites = [
         overwrite(Target::Role, SERVER, SEND, 1 << 40),
         overwrite(Target::Member, 51, 0, VIEW),
      ];
      let found = work_out(&asked(&roles, &overwrites));
      assert_eq!(found.channel[&11], "@everyone");
      assert!(found.denied.is_empty());
   }

   #[test]
   fn a_hidden_channel_leaves_nothing() {
      let mut roles = roles();
      let hidden = [overwrite(Target::Role, SERVER, 0, VIEW | SEND)];
      let found = work_out(&asked(&roles, &hidden));
      assert!(found.channel.is_empty() && !found.server.is_empty());
      assert_eq!(list(&found.denied), [(10, "overwrite for @everyone")]);
      roles[1].permissions = SEND;
      let found = work_out(&asked(&roles, &[]));
      assert_eq!(list(&found.denied), [(10, "not granted")]);
   }

   #[test]
   fn a_timeout_leaves_looking_and_reading() {
      let roles = roles();
      let overwrites = [overwrite(Target::Member, ME, 0, SEND)];
      let mut muted = asked(&roles, &overwrites);
      muted.timeout = Some(1001);
      let found = work_out(&muted);
      assert!(found.timed_out);
      assert_eq!(found.server.keys().copied().collect::<Vec<_>>(), [10, 16]);
      assert_eq!(found.channel.len(), 2);
      assert_eq!(list(&found.denied), [(11, "overwrite for this member")]);
      muted.timeout = Some(1000);
      assert!(!work_out(&muted).timed_out);
   }

   #[test]
   fn the_line_in_the_profile_stays_short() {
      let line = |roles: &[&str], all: Option<&str>| {
         Permissions {
            roles: roles.iter().map(|name| (*name).to_owned()).collect(),
            all: all.map(str::to_owned),
            server: Reasons::from([
               (10, String::new()),
               (11, String::new()),
               (63, String::new()),
            ]),
            ..Permissions::default()
         }
         .summary()
      };
      assert_eq!(line(&[], None), "@everyone · 2 permissions");
      assert_eq!(line(&["A", "B", "C"], None), "A · B · C · 2 permissions");
      assert_eq!(
         line(&["A", "B", "C", "D"], Some("Server owner")),
         "A · B · C · +1 · Server owner"
      );
   }

   #[test]
   fn the_order_is_the_one_people_know() {
      let reasons = Reasons::from([
         (11, "x".to_owned()),
         (3, "y".to_owned()),
         (10, "z".to_owned()),
      ]);
      let order = named(&reasons).map(|(name, _)| name).collect::<Vec<_>>();
      assert_eq!(order, ["View Channels", "Administrator", "Send Messages"]);
   }
}
