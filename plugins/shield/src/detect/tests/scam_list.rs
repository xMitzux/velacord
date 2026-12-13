use crate::detect::scam_list::{
   ScamList,
   parse_domain_list,
};

#[test]
fn the_list_matches_hosts_and_their_parents_but_never_official_sites() {
   let domains = parse_domain_list(r#"["Evil-Scam.com", "steamcommunity.com", "nodot", " free-nitro.gift "]"#)
      .unwrap_or_default();
   assert_eq!(domains, ["evil-scam.com", "steamcommunity.com", "free-nitro.gift"]);
   let list = ScamList::new(domains, 5);
   assert_eq!(list.len(), 2);
   assert!(list.is_scam_host("evil-scam.com"));
   assert!(list.is_scam_host("login.evil-scam.com"));
   assert!(!list.is_scam_host("notevil-scam.com"));
   assert!(!list.is_scam_host("steamcommunity.com"));

   let restored = ScamList::from_json(&list.to_json());
   assert!(restored.as_ref().is_some_and(|restored| restored.is_scam_host("free-nitro.gift")));
   assert_eq!(restored.map(|restored| restored.fetched_at), Some(5));
   assert!(parse_domain_list("{\"not\": \"a list\"}").is_none());
}
