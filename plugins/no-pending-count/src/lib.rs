#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "friendRequests",
      title = "Hide friend requests count",
      description = "Leaves open friend requests out of the numbers on Home, on Friends and in the inbox",
      default = true,
      tweak = HideFriendRequestCount
   )]
   #[expect(dead_code, reason = "the switch itself holds the change")]
   friend_requests:  bool,
   #[setting(
      key = "messageRequests",
      title = "Hide message requests count",
      description = "Leaves message requests out of the number on Home and on their own row. The row itself stays",
      default = true,
      tweak = HideMessageRequestCount
   )]
   #[expect(dead_code, reason = "the switch itself holds the change")]
   message_requests: bool,
}

struct NoPendingCount;

#[velacord_sdk::plugin(
   platform: "desktop",
   settings: Options,
   grants: [],
   description: "Removes the red numbers for friend requests and message requests that wait for an answer (Desktop)",
   version: "0.2.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NoPendingCount {}
