enum Site {
   Domain(&'static str),
   Brand(&'static str),
}

struct SiteTrackers {
   sites: &'static [Site],
   names: &'static [&'static str],
}

const X: &[Site] = &[
   Site::Domain("x.com"),
   Site::Domain("twitter.com"),
   Site::Domain("fixupx.com"),
   Site::Domain("fixvx.com"),
   Site::Domain("fxtwitter.com"),
   Site::Domain("vxtwitter.com"),
];

const TIKTOK: &[Site] = &[
   Site::Domain("tiktok.com"),
   Site::Domain("tnktok.com"),
   Site::Domain("vxtiktok.com"),
   Site::Domain("tfxktok.com"),
];

const AMAZON: &[Site] = &[Site::Brand("amazon")];

const EVERYWHERE_STARTS: [&str; 5] = ["utm_", "mtm_", "hsa_", "vero_", "oly_"];

const EVERYWHERE: [&str; 32] = [
   "fbclid",
   "gclid",
   "gclsrc",
   "dclid",
   "gbraid",
   "wbraid",
   "gad_source",
   "gad_campaignid",
   "srsltid",
   "_gl",
   "msclkid",
   "twclid",
   "ttclid",
   "yclid",
   "li_fat_id",
   "epik",
   "igsh",
   "igshid",
   "ref_src",
   "ref_url",
   "wickedid",
   "__s",
   "mc_cid",
   "mc_eid",
   "mkt_tok",
   "_hsenc",
   "_hsmi",
   "_openstat",
   "pk_campaign",
   "pk_source",
   "pk_medium",
   "pk_kwd",
];

const BY_SITE: [SiteTrackers; 19] = [
   SiteTrackers {
      sites: &[
         Site::Domain("youtube.com"),
         Site::Domain("youtu.be"),
         Site::Domain("youtube-nocookie.com"),
      ],
      names: &["feature", "pp", "si"],
   },
   SiteTrackers {
      sites: &[Site::Domain("spotify.com"), Site::Domain("spotify.link")],
      names: &[
         "si",
         "pi",
         "dlsi",
         "sp_cid",
         "_branch_match_id",
         "_branch_referrer",
      ],
   },
   SiteTrackers {
      sites: AMAZON,
      names: &[
         "ref",
         "ref_*",
         "tag",
         "th",
         "psc",
         "qid",
         "sr",
         "crid",
         "dib",
         "dib_tag",
         "sprefix",
         "social_share",
         "content-id",
         "cv_ct_cx",
         "linkcode",
         "linkid",
         "camp",
         "creative",
         "creativeasin",
         "ascsubtag",
         "pd_rd_*",
         "pf_rd_*",
         "_encoding",
         "__mk_*",
         "aaxitk",
         "colid",
         "coliid",
         "dchild",
         "refrid",
         "rnid",
         "skiptwisterog",
         "spia",
         "starsleft",
      ],
   },
   SiteTrackers {
      sites: &[Site::Domain("reddit.com"), Site::Domain("redd.it")],
      names: &[
         "share_id",
         "rdt",
         "ref",
         "ref_source",
         "ref_campaign",
         "correlation_id",
         "post_fullname",
         "post_index",
      ],
   },
   SiteTrackers {
      sites: &[
         Site::Domain("instagram.com"),
         Site::Domain("threads.net"),
         Site::Domain("threads.com"),
      ],
      names: &["xmt", "slof"],
   },
   SiteTrackers {
      sites: TIKTOK,
      names: &[
         "s",
         "t",
         "_t",
         "_r",
         "_d",
         "u_code",
         "iid",
         "is_from_webapp",
         "is_copy_url",
         "sender_device",
         "sender_web_id",
         "web_id",
         "sec_user_id",
         "sec_uid",
         "share_*",
         "social_share_type",
         "tt_from",
         "ug_btm",
         "checksum",
         "timestamp",
         "user_id",
      ],
   },
   SiteTrackers {
      sites: X,
      names: &["s", "t", "cxt"],
   },
   SiteTrackers {
      sites: &[Site::Domain("soundcloud.com")],
      names: &["si"],
   },
   SiteTrackers {
      sites: &[Site::Brand("ebay")],
      names: &[
         "_trk*", "mkevt", "mkcid", "mkrid", "campid", "toolid", "customid", "ssspo", "sssrc",
         "ssuid", "media", "amdata", "itmmeta", "itmprp", "_from", "hash",
      ],
   },
   SiteTrackers {
      sites: &[Site::Brand("google")],
      names: &[
         "ved",
         "ei",
         "sei",
         "oq",
         "aqs",
         "rlz",
         "biw",
         "bih",
         "dpr",
         "uact",
         "sclient",
         "sourceid",
         "iflsig",
         "sca_*",
         "gs_*",
         "fbs",
         "cshid",
         "pcampaignid",
         "sxsrf",
         "ie",
         "client",
      ],
   },
   SiteTrackers {
      sites: &[
         Site::Domain("docs.google.com"),
         Site::Domain("drive.google.com"),
      ],
      names: &["usp", "ouid"],
   },
   SiteTrackers {
      sites: &[Site::Domain("facebook.com"), Site::Domain("fb.watch")],
      names: &[
         "mibextid",
         "rdid",
         "share_url",
         "fref",
         "hc_ref",
         "__tn__",
         "__cft__*",
         "paipv",
         "eav",
         "sfnsn",
      ],
   },
   SiteTrackers {
      sites: &[Site::Domain("linkedin.com")],
      names: &[
         "trk",
         "trkinfo",
         "trackingid",
         "refid",
         "lipi",
         "lici",
         "midtoken",
         "midsig",
         "trkemail",
         "rcm",
         "eid",
         "originalsubdomain",
      ],
   },
   SiteTrackers {
      sites: &[Site::Domain("twitch.tv")],
      names: &["tt_content", "tt_medium", "tt_email_id"],
   },
   SiteTrackers {
      sites: &[Site::Brand("aliexpress")],
      names: &[
         "spm",
         "scm",
         "scm_id",
         "scm-url",
         "pvid",
         "algo_*",
         "aff_*",
         "terminal_id",
         "afsmartredirect",
         "gatewayadapt",
         "pdp_*",
         "utparam",
         "gps-id",
         "btsid",
         "sk",
      ],
   },
   SiteTrackers {
      sites: &[
         Site::Domain("steampowered.com"),
         Site::Domain("steamcommunity.com"),
      ],
      names: &["snr"],
   },
   SiteTrackers {
      sites: &[Site::Brand("etsy")],
      names: &[
         "click_key",
         "click_sum",
         "ref",
         "organic_search_click",
         "ga_*",
      ],
   },
   SiteTrackers {
      sites: &[Site::Domain("imdb.com")],
      names: &["ref_", "pf_rd_*"],
   },
   SiteTrackers {
      sites: &[Site::Domain("netflix.com")],
      names: &["trackid", "tctx", "trkid"],
   },
];

impl Site {
   fn covers(&self, host: &str) -> bool {
      match self {
         Self::Domain(domain) => {
            host
               .strip_suffix(domain)
               .is_some_and(|before| before.is_empty() || before.ends_with('.'))
         },
         Self::Brand(brand) => {
            let labels = host.split('.').collect::<Vec<_>>();
            labels
               .iter()
               .enumerate()
               .any(|(at, label)| label == brand && is_country_or_com(&labels[at + 1..]))
         },
      }
   }
}

fn is_country_or_com(labels: &[&str]) -> bool {
   matches!(labels.len(), 1 | 2)
      && labels.iter().all(|label| {
         matches!(label.len(), 2 | 3) && label.bytes().all(|letter| letter.is_ascii_alphabetic())
      })
}

fn is_on(host: &str, sites: &[Site]) -> bool {
   sites.iter().any(|site| site.covers(host))
}

fn decoded(name: &str) -> String {
   let bytes = name.as_bytes();
   let mut out = Vec::with_capacity(bytes.len());
   let mut at = 0;
   while let Some(byte) = bytes.get(at) {
      let sign = (*byte == b'%')
         .then(|| name.get(at + 1..at + 3))
         .flatten()
         .filter(|digits| digits.bytes().all(|digit| digit.is_ascii_hexdigit()))
         .and_then(|digits| u8::from_str_radix(digits, 16).ok());
      out.push(sign.unwrap_or(*byte));
      at += if sign.is_some() { 3 } else { 1 };
   }
   String::from_utf8_lossy(&out).to_ascii_lowercase()
}

fn fits(name: &str, rule: &str) -> bool {
   rule
      .strip_suffix('*')
      .map_or_else(|| name == rule, |start| name.starts_with(start))
}

pub fn is_tracker(host: &str, parameter: &str) -> bool {
   let name = decoded(parameter);
   if EVERYWHERE.contains(&name.as_str())
      || EVERYWHERE_STARTS
         .iter()
         .any(|start| name.starts_with(start))
   {
      return true;
   }
   BY_SITE
      .iter()
      .filter(|entry| is_on(host, entry.sites))
      .any(|entry| entry.names.iter().any(|rule| fits(&name, rule)))
}

pub fn is_one_post(host: &str, path: &str) -> bool {
   let words: &[&str] = if is_on(host, X) {
      &["status"]
   } else if is_on(host, TIKTOK) {
      &["video", "photo"]
   } else {
      return false;
   };
   let parts = path.split('/').collect::<Vec<_>>();
   parts.windows(2).any(|pair| {
      words.contains(&pair[0])
         && !pair[1].is_empty()
         && pair[1].bytes().all(|digit| digit.is_ascii_digit())
   })
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_brand_counts_with_any_country_and_any_part_before_it() {
      for host in [
         "amazon.de",
         "www.amazon.co.uk",
         "smile.amazon.de",
         "amazon.com.au",
      ] {
         assert!(is_on(host, AMAZON), "{host}");
      }
      for host in [
         "amazon",
         "amazon.evil.com",
         "myamazon.de",
         "amazon.de.evil.com",
         "amazon.c0m",
      ] {
         assert!(!is_on(host, AMAZON), "{host}");
      }
      assert!(is_tracker("de.aliexpress.com", "spm") && is_tracker("aliexpress.us", "spm"));
      assert!(is_tracker("news.google.com", "ved"));
   }

   #[test]
   fn encoded_names_are_read() {
      assert_eq!(decoded("utm%5Fsource"), "utm_source");
      assert_eq!(decoded("%5futm%"), "_utm%");
      assert_eq!(decoded("a%zz%+1%é"), "a%zz%+1%é");
      assert!(is_tracker("example.com", "utm%5Fsource") && is_tracker("example.com", "%66bclid"));
   }

   #[test]
   fn the_names_of_every_site_are_known() {
      for name in ["ref_src", "ref_url", "igsh", "__s", "wickedid"] {
         assert!(is_tracker("example.com", name), "{name}");
      }
      let by_site: [(&str, &[&str]); 6] = [
         ("amazon.de", &[
            "_encoding",
            "__mk_de_DE",
            "dchild",
            "rnid",
            "aaxitk",
            "colid",
            "coliid",
            "refRID",
            "spIA",
            "skipTwisterOG",
            "starsLeft",
            "ref_",
            "ref_src_page",
         ]),
         ("facebook.com", &["sfnsn"]),
         ("google.com", &["sxsrf", "ie", "client"]),
         ("linkedin.com", &["eid", "originalSubdomain"]),
         ("ebay.de", &["_from", "hash"]),
         ("aliexpress.com", &[
            "pdp_npi", "utparam", "gps-id", "btsid", "sk",
         ]),
      ];
      for (host, names) in by_site {
         for name in names {
            assert!(is_tracker(host, name), "{host} {name}");
            assert!(!is_tracker("example.com", name), "{name}");
         }
      }
   }
}
