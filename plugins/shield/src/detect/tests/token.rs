use crate::detect::token::{
   base64url_to_text,
   contains_own_token,
};

const USER: &str = "123456789012345678";

fn shaped_like_a_token(id_part: &str) -> String {
   format!("{id_part}.AbCdEf.{}", "x".repeat(27))
}

#[test]
fn the_first_part_of_a_token_names_its_owner() {
   assert_eq!(
      base64url_to_text("MTIzNDU2Nzg5MDEyMzQ1Njc4").as_deref(),
      Some(USER)
   );
   assert_eq!(base64url_to_text("MTIz").as_deref(), Some("123"));
   assert_eq!(base64url_to_text("M"), None);
}

#[test]
fn only_your_own_token_counts() {
   let own = shaped_like_a_token("MTIzNDU2Nzg5MDEyMzQ1Njc4");
   assert!(contains_own_token(&format!("here you go {own} bye"), USER));
   let someone_else = shaped_like_a_token("OTk5OTk5OTk5OTk5OTk5OTk5");
   assert!(!contains_own_token(&someone_else, USER));
   assert!(!contains_own_token(
      "just a normal message with version 1.2.3",
      USER
   ));
   assert!(!contains_own_token(&own, ""));
   let mfa = format!("mfa.{}", "y".repeat(30));
   assert!(contains_own_token(&format!("{mfa} {USER}"), USER));
   assert!(!contains_own_token(&mfa, USER));
}
