use crate::detect::scam_list::ScamList;

fn list() -> ScamList {
   ScamList::from_list(
      r#"["Evil-Scam.com", "steamcommunity.com", "nodot", 7, " free-nitro.gift ", "free-nitro.gift"]"#,
      5,
   )
   .expect("a list of hosts")
}

#[test]
fn the_list_matches_hosts_and_their_parents_but_never_official_sites() {
   let list = list();
   assert_eq!(list.len(), 2);
   assert!(list.is_scam_host("evil-scam.com"));
   assert!(list.is_scam_host("login.evil-scam.com"));
   assert!(!list.is_scam_host("notevil-scam.com"));
   assert!(!list.is_scam_host("steamcommunity.com"));
   assert!(!list.is_scam_host("com"));
   assert!(ScamList::from_list("{\"not\": \"a list\"}", 5).is_none());
}

#[test]
fn a_saved_list_comes_back_the_same() {
   let saved = list().to_json();
   assert!(
      crate::detect::json::Json::parse(&saved).is_some(),
      "storage only takes JSON"
   );
   let restored = ScamList::from_json(&saved).expect("our own format");
   assert_eq!(restored.to_json(), saved);
   assert!(restored.is_scam_host("free-nitro.gift") && restored.is_scam_host("evil-scam.com"));
   assert!(ScamList::from_json(&saved.replace("hosts\":\"", "hosts\":\"!")).is_none());
}

#[test]
fn a_list_saved_by_an_older_version_still_works() {
   let old = r#"{"fetchedAt":5,"domains":["evil-scam.com","free-nitro.gift"]}"#;
   let restored = ScamList::from_json(old).expect("the old format");
   assert_eq!((restored.len(), restored.fetched_at), (2, 5));
   assert!(restored.is_scam_host("login.evil-scam.com"));
   assert!(ScamList::from_json(r#"{"fetchedAt":5,"domains":[]}"#).is_none());
}
