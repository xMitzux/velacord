use super::*;

fn with(permissions: &[Permission]) -> Permissions {
   Permissions(permissions.iter().copied().collect())
}

fn message(content: &str) -> Links {
   Links::scan(&serde_json::json!({ "content": content }).to_string())
}

#[test]
fn every_permission_has_its_own_words() {
   for (place, (permission, [name, ..])) in EVERY.into_iter().enumerate() {
      assert_eq!(permission as usize, place, "{name}");
      assert_eq!(permission.to_string(), name);
   }
}

#[test]
fn full_access_covers_every_other_permission() {
   let hooks = with(&[Permission::Hooks]);
   for (permission, _) in EVERY {
      assert!(hooks.allows(permission), "{permission}");
   }
   let newer = with(&[Permission::Hooks, Permission::Sharing, Permission::Http]);
   assert!(hooks.widened(&newer).is_empty());
}

#[test]
fn a_link_away_from_discord_needs_web_requests() {
   let (none, http) = (with(&[]), with(&[Permission::Http]));
   for (url, stays) in [
      ("https://discord.com/channels/1/2", true),
      ("https://CDN.discordapp.com:443/a.png", true),
      ("discord://-/channels/1/2", true),
      ("https://notdiscord.com/", false),
      ("https://discord.com.example.org/", false),
      ("https://discord.com@example.org/", false),
      ("https://discord.com\\@example.org/", false),
      ("https://exa%6dple.org/", false),
   ] {
      assert_eq!(none.link(url), stays, "{url}");
      assert!(http.link(url), "{url}");
      assert!(!none.fetch(url), "{url}");
   }
   for url in [
      "file:///C:/Windows/notepad.exe",
      "https://",
      "javascript:alert(1)",
   ] {
      assert!(
         !none.link(url) && !http.link(url) && !http.fetch(url),
         "{url}"
      );
   }
}

#[test]
fn a_picture_from_the_web_needs_web_requests_even_when_its_address_is_broken_up() {
   let (none, http) = (with(&[]), with(&[Permission::Http]));
   assert!(none.image("res://ic_mana_id"));
   assert!(none.image("https://cdn.discordapp.com/a.png"));
   for uri in [
      "https://example.org/a.png",
      "HTTP://example.org/a.png",
      "h\nttps://example.org/a.png",
      "ht\ttp://example.org/a.png",
      "\u{1}https://example.org/a.png",
      "h\nttps://example.org/a.png#https://discord.com/",
   ] {
      assert!(!none.image(uri), "{uri:?}");
      assert!(http.image(uri), "{uri:?}");
   }
   for uri in ["/\r\n/example.org/a.png", "\u{1f} //example.org/a.png"] {
      assert!(!none.image(uri), "{uri:?}");
   }
}

#[test]
fn a_changed_message_may_only_gain_links_with_web_requests() {
   let before = message("hi");
   let after = message("https://example.org/ https://exa%6dple.org/ https://[::1]/ http://x.y");
   let refused = |permissions: &Permissions| permissions.added(&before, &after, |_| false);
   assert_eq!(refused(&with(&[])), Some(LinkHost::Named("x.y".to_owned())));
   for permissions in [with(&[Permission::Http]), with(&[Permission::Hooks])] {
      assert!(permissions.reaches_everything());
      assert_eq!(refused(&permissions), None);
   }
   assert_eq!(with(&[]).added(&before, &after, |_| true), None);
}

#[test]
fn a_shortened_link_is_still_the_old_one() {
   let old = "https://open.example.org/track/64?a=1&si=cd24&b=2\u{1f600}";
   let added = |new: &str| {
      with(&[])
         .added(&message(old), &message(new), |_| false)
         .is_some()
   };
   assert!(!added("https://open.example.org/track/64?a=1&b=2\u{1f600}"));
   assert!(!added("https://open.example.org/track/64\u{1f600}"));
   assert!(added("https://open.example.org/track/65\u{1f600}"));
   assert!(added("https://open.example.org/track/64?b=2\u{1f600}&a=1"));
   assert!(added("https://open.example.org/track/64?c=3"));
}

#[test]
fn marks_right_behind_a_link_do_not_make_it_a_new_one() {
   let page = "https://a.b/c";
   let known = Links::in_text(page);
   for covered in ["||{}||", "`{}`", "look ||*{}*||.", "**`{}`**"] {
      let covered = covered.replace("{}", page);
      let now = Links::in_text(&covered);
      assert!(now.urls().all(|url| known.vouch_for(url)), "{covered}");
   }
   for other in ["https://a.b/c|d", "https://a.b/c`d", "https://a.b/c||/d"] {
      let now = Links::in_text(other);
      assert!(!now.urls().all(|url| known.vouch_for(url)), "{other}");
   }
}

#[test]
fn links_are_found_wherever_a_payload_hides_them() {
   let urls = |text: &str| {
      Links::scan(text)
         .urls()
         .map(str::to_owned)
         .collect::<Vec<_>>()
   };
   assert_eq!(
      urls(r#"{"https://a.b/": [1, {"x": "see \u0068ttps:\/\/c.d/e."}]}"#),
      ["https://a.b/", "https://c.d/e"]
   );
   assert_eq!(urls("no json, HTTP://a.b/ and http:x"), [
      "HTTP://a.b/",
      "http:x"
   ]);
   assert_eq!(urls(r#"{"broken": "\ud800 https://a.b/c"#), [
      "https://a.b/c"
   ]);
   let hidden = "https://e.f/"
      .bytes()
      .map(|byte| format!("{byte:02x}"))
      .collect::<String>();
   assert_eq!(urls(&format!("[\"<:phx_u_{hidden}:1>\"]")), [
      "https://e.f/"
   ]);
   assert_eq!(where_badge_leads(&hidden).as_deref(), Some("https://e.f/"));
   assert_eq!(where_badge_leads(&hidden[1..]), None);
   assert_eq!(where_badge_leads(""), None);
   assert!(
      Links::inside_payload("https://a.b/")
         .urls()
         .next()
         .is_none()
   );
}

#[test]
fn a_repeated_field_does_not_count_as_known() {
   let twice = r#"{"content": "https://a.b/", "content": "x"}"#;
   assert!(Links::inside_payload(twice).urls().next().is_none());
   assert!(Links::scan(twice).urls().next().is_some());
}

#[test]
fn only_a_whole_address_counts_as_a_web_address() {
   for (address, host) in [
      ("https://pins.example/icon.webp", Some("pins.example")),
      ("HTTP://Pins.Example:8443", Some("pins.example")),
      ("shttps://pins.example", None),
      ("pins.example/icon.webp", None),
      ("//pins.example/icon.webp", None),
      ("https:pins.example", None),
      ("", None),
   ] {
      assert_eq!(is_web_address(address), host.is_some(), "{address}");
      if host.is_some() {
         assert_eq!(host_in_url(address).as_deref(), host);
      }
   }
}
