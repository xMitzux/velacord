use std::collections::BTreeSet;

use serde_json::{
   Value,
   json,
};

use crate::{
   shape::{
      self,
      Fit,
   },
   world::{
      Bond,
      World,
   },
};

pub const CHECKED: [&str; 6] = [
   "list_guilds",
   "list_unread_channels",
   "guild_mute_settings",
   "get_settings",
   "get_locale",
   "list_relationships",
];

pub fn answer(world: &mut World, request: &str) -> Option<Value> {
   let request = serde_json::from_str::<Value>(request).ok()?;
   match request["type"].as_str()? {
      "list_guilds" => {
         Some(
            world
               .servers
               .iter()
               .map(|server| guild(world, server.id))
               .collect(),
         )
      },
      "list_unread_channels" => Some(json!([])),
      "guild_mute_settings" => {
         request["guild_id"].as_str()?;
         Some(json!({ "state": { "muted": false, "expired": false } }))
      },
      "ack_guilds" => {
         let guilds = request["guild_ids"].as_array()?;
         guilds.iter().all(Value::is_string).then_some(Value::Null)
      },
      "get_locale" => Some(json!({ "locale": world.locale.as_deref().unwrap_or("en-US") })),
      "get_settings" => Some(json!({ "show_current_game": !world.private })),
      "set_setting" if request["key"] == "status.show_current_game" => {
         world.private = !request["value"].as_bool()?;
         Some(Value::Null)
      },
      "list_relationships" if request["filter"] == "online" => {
         let friends = world
            .people
            .iter()
            .filter(|person| person.bond == Some(Bond::Friend));
         Some(friends.map(|friend| online(friend.id)).collect())
      },
      _ => None,
   }
}

fn guild(world: &World, id: u64) -> Value {
   json!({ "id": id.to_string(), "name": world.server_name(id), "unread": false, "mentions": 0 })
}

fn online(friend: u64) -> Value {
   json!({ "user_id": friend.to_string(), "name": format!("user {friend}"), "status": "online" })
}

pub fn check(command: &str, reply: &str) -> Result<BTreeSet<String>, String> {
   let shape = shape::of(command).ok_or_else(|| format!("{command} has no known shape"))?;
   let reply =
      serde_json::from_str::<Value>(reply).map_err(|_| "this can't be read as JSON".to_owned())?;
   let fit = Fit::of(&json!({ "ok": shape }), &reply);
   if fit.wrong.is_empty() {
      Ok(fit.unknown)
   } else {
      let wrong = fit.wrong.into_iter().collect::<BTreeSet<String>>();
      Err(wrong.into_iter().collect::<Vec<String>>().join(", "))
   }
}

pub fn guild_ids(reply: &str) -> Option<Vec<String>> {
   let reply = serde_json::from_str::<Value>(reply).ok()?;
   let guilds = reply["ok"].as_array()?;
   guilds
      .iter()
      .map(|guild| guild["id"].as_str().map(str::to_owned))
      .collect()
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn every_own_answer_has_the_shape_asked_of_the_real_client() {
      let mut world = World::default();
      let server = world.with_new_server();
      let friend = world.add_person();
      world.person(friend).bond = Some(Bond::Friend);
      for command in CHECKED {
         let request =
            json!({ "type": command, "guild_id": server.to_string(), "filter": "online" });
         let own = answer(&mut world, &request.to_string()).unwrap();
         let whole = json!({ "ok": own }).to_string();
         assert_eq!(check(command, &whole), Ok(BTreeSet::new()), "{command}");
      }
   }

   #[test]
   fn a_changed_answer_is_named_without_its_content() {
      let changed =
         r#"{ "ok": [{ "id": "1", "title": "secret", "unread": false, "mentions": 0 }] }"#;
      assert_eq!(
         check("list_guilds", changed),
         Err("ok.*.name is missing".to_owned())
      );
      assert!(check("list_guilds", "no").is_err() && check("list_gilds", changed).is_err());
   }

   #[test]
   fn the_game_can_be_hidden_and_a_strange_request_is_refused() {
      let mut world = World::default();
      let hide = r#"{ "type": "set_setting", "key": "status.show_current_game", "value": false }"#;
      assert_eq!(answer(&mut world, hide), Some(Value::Null));
      let settings = answer(&mut world, r#"{ "type": "get_settings" }"#).unwrap();
      assert_eq!(settings["show_current_game"], false);
      assert_eq!(
         answer(&mut world, r#"{ "type": "ack_guilds", "guild_ids": [1] }"#),
         None
      );
      assert_eq!(
         answer(&mut world, r#"{ "type": "delete_everything" }"#),
         None
      );
   }
}
