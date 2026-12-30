mod swaps;

use swaps::Swap;
use velacord_sdk::{
   Hold,
   Spot,
   Verdict,
   typing::{
      self,
      Moment,
   },
};

const OUTGOING: u32 = 1;
const SCHEMES: [&str; 2] = ["https://", "http://"];

velacord_sdk::options! {
   twitter = switch(on),
      "X / Twitter",
      "Change links to x.com and twitter.com when you send them";

   twitter_domain = one_of XSite {
      *Fixupx as "fixupx.com" "fixupx.com",
      Fxtwitter as "fxtwitter.com" "fxtwitter.com",
      Vxtwitter as "vxtwitter.com" "vxtwitter.com",
      Custom "custom",
   },
      "Mirror for X and Twitter",
      "The site the changed link points to. Pick another one when previews stop working";

   custom_twitter_domain = line,
      "Your own domain for X and Twitter",
      "Your own site for X links, like fixupx.com. It is used instead of the one picked above";

   instagram = switch(on),
      "Instagram",
      "Change links to instagram.com when you send them";

   instagram_domain = one_of InstagramSite {
      *Kk as "kkinstagram.com" "kkinstagram.com",
      Kirk as "kirkstagram.com" "kirkstagram.com",
      Ee as "eeinstagram.com" "eeinstagram.com",
      Vx as "vxinstagram.com" "vxinstagram.com",
      Ez as "instagramez.com" "instagramez.com",
      Custom "custom",
   },
      "Instagram mirror",
      "The site the changed link points to. Pick another one when previews stop working";

   custom_instagram_domain = line,
      "Your own domain for Instagram",
      "Your own site for Instagram links. It is used instead of the one picked above";

   tiktok = switch(on),
      "TikTok",
      "Change links to tiktok.com when you send them";

   tiktok_domain = one_of TiktokSite {
      *Tnktok as "tnktok.com" "tnktok.com",
      Vxtiktok as "vxtiktok.com" "vxtiktok.com",
      Tfxktok as "tfxktok.com" "tfxktok.com",
      Custom "custom",
   },
      "TikTok mirror",
      "The site the changed link points to. Pick another one when previews stop working";

   custom_tiktok_domain = line,
      "Your own domain for TikTok",
      "Your own site for TikTok links. It is used instead of the one picked above";

   custom_rules = line,
      "Your own swaps of domains",
      "Other sites to change, as old=new with commas between them, like reddit.com=rxddit.com, bsky.app=bskx.app";
}

#[derive(Default)]
struct State {
   swaps: Vec<Swap>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn scheme_length(text: &str) -> Option<usize> {
   SCHEMES.iter().map(|scheme| scheme.len()).find(|length| {
      text.get(..*length).is_some_and(|start| {
         SCHEMES
            .iter()
            .any(|scheme| start.eq_ignore_ascii_case(scheme))
      })
   })
}

fn host_length(address: &str) -> usize {
   address
      .find(|letter: char| !letter.is_ascii_alphanumeric() && !matches!(letter, '.' | '-'))
      .unwrap_or(address.len())
}

fn leads_to_a_page(after_host: &str) -> bool {
   after_host
      .strip_prefix('/')
      .and_then(|path| path.chars().next())
      .is_some_and(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '@' | '_'))
}

fn with_mirrors(text: &str, swaps: &[Swap]) -> String {
   let mut out = String::with_capacity(text.len() + 16);
   let mut rest = text;
   while let Some(at) = rest.find(['h', 'H']) {
      out.push_str(&rest[..at]);
      rest = &rest[at..];
      let Some(scheme) = scheme_length(rest) else {
         out.push_str(&rest[..1]);
         rest = &rest[1..];
         continue;
      };
      let (start, address) = rest.split_at(scheme);
      let (host, after_host) = address.split_at(host_length(address));
      let mirror = swaps
         .iter()
         .filter(|_| leads_to_a_page(after_host))
         .find_map(|swap| swap.apply(&host.to_ascii_lowercase()));
      out.push_str(start);
      out.push_str(mirror.as_deref().unwrap_or(host));
      rest = after_host;
   }
   out.push_str(rest);
   out
}

struct FixEmbeds;

#[velacord_sdk::plugin(
   options: Options,
   web: true,
   description: "Changes the X, Instagram and TikTok links you send, and other sites you add, so that they get a working preview",
   warning: "Changes X, Instagram and TikTok links you send to mirror sites run by others, like fixupx.com. Those sites see the link when Discord loads the preview or someone clicks it",
   version: "1.3.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FixEmbeds {
   async fn start() -> Result<(), String> {
      typing::follow(OUTGOING, Moment::Send).hold()?;
      STATE.with_borrow_mut(|state| {
         state.swaps = swaps::from_options(&Options::load());
      });
      Ok(())
   }

   fn before_send(_tag: u32, text: String, _place: Spot) -> Verdict {
      let changed = STATE.with_borrow(|state| with_mirrors(&text, &state.swaps));
      if changed == text {
         Verdict::Keep
      } else {
         Verdict::Swap(changed)
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.swaps = swaps::from_options(&options));
   }
}
