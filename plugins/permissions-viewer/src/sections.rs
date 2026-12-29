use super::{
   EVERYONE,
   GOLD,
   GREEN,
   RED,
   VIOLET,
   names::GROUPS,
   rights::{
      Permissions,
      Reasons,
      named,
   },
};

#[derive(Debug, Default)]
pub struct Section {
   pub title:  String,
   pub text:   String,
   pub accent: Option<u32>,
   pub chips:  Vec<String>,
   pub pill:   Option<u32>,
}

fn grouped(place: &str, reasons: &Reasons) -> Vec<Section> {
   let cards = GROUPS
      .iter()
      .filter_map(|(group, permissions)| {
         let lines = permissions
            .iter()
            .filter_map(|(bit, name)| {
               Some(match reasons.get(bit)?.as_str() {
                  EVERYONE => format!("✅ {name}"),
                  reason => format!("✅ {name} ({reason})"),
               })
            })
            .collect::<Vec<_>>();
         (!lines.is_empty()).then(|| {
            Section {
               title: format!("{place} · {group} ({})", lines.len()),
               text: lines.join("\n"),
               accent: Some(GREEN),
               ..Default::default()
            }
         })
      })
      .collect::<Vec<_>>();
   if cards.is_empty() {
      return vec![Section {
         title: place.to_owned(),
         text: "No permissions".to_owned(),
         accent: Some(GREEN),
         ..Default::default()
      }];
   }
   cards
}

pub fn build_sections(channel: Option<&str>, permissions: &Permissions) -> Vec<Section> {
   let roles = std::iter::once(EVERYONE.to_owned())
      .chain(permissions.roles.iter().cloned())
      .collect::<Vec<_>>();
   let mut sections = vec![Section {
      title: format!("Roles ({})", roles.len()),
      text: roles.join(" · "),
      accent: Some(VIOLET),
      chips: roles,
      ..Default::default()
   }];
   if let Some(all) = &permissions.all {
      sections.push(Section {
         title: "All permissions".to_owned(),
         text: format!("{all}: can do everything here"),
         accent: Some(GOLD),
         ..Default::default()
      });
      return sections;
   }

   let channel = channel.filter(|name| !name.is_empty()).unwrap_or("channel");
   sections.extend(grouped("Server", &permissions.server));
   sections.extend(grouped(&format!("In #{channel}"), &permissions.channel));
   let denied = named(&permissions.denied)
      .map(|(name, reason)| format!("❌ {name} ({reason})"))
      .collect::<Vec<_>>();
   if !denied.is_empty() {
      sections.push(Section {
         title: format!("Denied in #{channel} ({})", denied.len()),
         text: denied.join("\n"),
         accent: Some(RED),
         ..Default::default()
      });
   }
   if permissions.timed_out {
      sections.push(Section {
         text: "Timed out, so only View Channels and Read Message History apply.".to_owned(),
         accent: Some(RED),
         ..Default::default()
      });
   }
   sections
}

pub fn as_text(title: &str, sections: &[Section]) -> String {
   let mut parts = vec![title.to_owned()];
   parts.extend(sections.iter().map(|section| {
      if section.title.is_empty() {
         section.text.clone()
      } else {
         format!("{}\n{}", section.title, section.text)
      }
   }));
   parts.join("\n\n")
}

#[cfg(test)]
mod tests {
   use super::*;

   fn reasons(list: &[(u32, &str)]) -> Reasons {
      list
         .iter()
         .map(|(bit, reason)| (*bit, (*reason).to_owned()))
         .collect()
   }

   #[test]
   fn the_whole_page_can_be_copied() {
      let permissions = Permissions {
         roles: vec!["Mod · Team".to_owned()],
         server: reasons(&[(10, EVERYONE), (1, "Mod · Team"), (63, EVERYONE)]),
         denied: reasons(&[(20, "overwrite for this member"), (10, "not granted")]),
         timed_out: true,
         ..Permissions::default()
      };
      let sections = build_sections(Some("general"), &permissions);
      assert_eq!(sections[0].chips, [EVERYONE, "Mod · Team"]);
      let expected = "Permissions · Ada\n\nRoles (2)\n@everyone · Mod · Team\n\nServer · General (2)\n✅ View \
                      Channels\n✅ Kick Members (Mod · Team)\n\nIn #general\nNo permissions\n\nDenied in #general \
                      (2)\n❌ View Channels (not granted)\n❌ Connect (overwrite for this member)\n\nTimed out, so \
                      only View Channels and Read Message History apply.";
      assert_eq!(as_text("Permissions · Ada", &sections), expected);
   }

   #[test]
   fn an_owner_gets_one_card() {
      let permissions = Permissions {
         all: Some("Server owner".to_owned()),
         ..Permissions::default()
      };
      let sections = build_sections(None, &permissions);
      assert_eq!(sections.len(), 2);
      assert_eq!(sections[1].text, "Server owner: can do everything here");
      assert_eq!(sections[0].text, EVERYONE);
   }

   #[test]
   fn a_channel_without_a_name_is_called_channel() {
      let sections = build_sections(Some(""), &Permissions::default());
      assert_eq!(sections[2].title, "In #channel");
   }
}
