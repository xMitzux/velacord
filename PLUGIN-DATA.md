# What plugins send and do

Every plugin shows this note in the catalog before you install it. This page is made from the same notes in the code.

Velacord itself does not send your messages, your token or your files anywhere. It contacts velacord.dev for updates and plugins, and GitHub for the files. What each plugin is allowed to do is listed on its page on velacord.dev/plugins.

## Plugins that can use the web

| Plugin | What it does |
| --- | --- |
| Animal Pics | Asks thecatapi.com, dog.ceo or randomfox.ca for a picture each time you use /cat, /dog or /fox |
| Copy File Contents | Downloads the file from Discord when you press Copy file contents. Nothing is uploaded |
| DeArrow | Sends the video ID of YouTube links in all messages you receive or open to DeArrow (sponsor.ajay.app). New thumbnails come from dearrow-thumb.ajay.app |
| Dictionary | Sends the word you look up to dictionaryapi.dev for /define or to Urban Dictionary for /urban |
| Expression Manager | Downloads the emoji from Discord when you copy it, then uploads it to the server you picked. It uses no other site |
| File Author Check | Downloads the PDF or Office file you just sent from Discord by itself to check it on your PC. Nothing is uploaded |
| File Hash | Only when you press Look up on VirusTotal, opens virustotal.com in your browser with the file's fingerprint. The file itself is never uploaded |
| File Upload | Sends the file you pick with /upload, and the token or password you entered, to the service you chose: your Zipline, nest.rip or your WebDAV storage |
| Fix Embeds | Changes X, Instagram and TikTok links you send to mirror sites run by others, like fixupx.com. Those sites see the link when Discord loads the preview or someone clicks it |
| GIF Collections | Opening your collections can load the GIFs straight from the site they are on, like Tenor or Giphy |
| GIF Names | Naming a GIF or opening the library can load the GIFs straight from the site they are on, like Tenor or Giphy |
| GIF Provider Switcher | Sends your GIF searches and your language to Tenor or Giphy, whichever you pick, and asks them for popular GIFs when you open the GIF picker. Tenor is the default |
| GitHub Repos | Sends the GitHub name or ID linked on someone's profile to api.github.com when you open the GitHub tab there |
| Global Badges | Only if you turn on your own Velacord badge, tells velacord.dev your Discord ID so others can see it. To show badges it sends the IDs of people on your screen to velacord.dev, and downloads the list of community badges from an external badge service |
| Link Destination | After you press Check the links, contacts every site the links lead through. Those sites see your IP address. It stops before known IP loggers, but it can't know all of them |
| Message Vault | Saves deleted and edited messages on this PC, from DMs and the servers you pick. Pictures in those chats are downloaded from Discord as they arrive. A link preview picture you open can load from its original site, which then sees your IP address |
| Music Presence | Every 30 seconds sends your Last.fm username and API key to Last.fm to ask what you are listening to, and shows that song on your Discord profile |
| Platform Indicators | Downloads its device icons from velacord.dev, which sees your IP address. No IDs or names are sent |
| Profile Sets | Downloads your avatar from Discord when you save a set and changes your real Discord profile when you switch. The sets stay on your PC |
| Reading List | Opens a saved link in your browser when you press Open. It contacts no site by itself |
| Reverse Image Search | Opens the search engine you pick in your browser and gives it the link of the picture: Google, Yandex, Bing, TinEye, SauceNAO or IQDB |
| ReviewDB | Sends the ID of the person whose reviews you open to ReviewDB (manti.vendicated.dev). Once you log in, ReviewDB knows your Discord account and gets your login with every request, including one at each start to look for new reviews. Pictures in reviews load from the sites the reviewers linked |
| Save Favorite GIFs | Only when you use the only_working option, contacts the website of each favorite GIF to see if its link still works. Those sites see your IP address |
| Shield | Downloads files from your chats by itself to check them, even in chats you haven't opened. They come from Discord. Also looks up invites at Discord and gets a list of scam sites from phish.sinking.yachts every 12 hours. Your messages, links and files are not sent there |
| Song Link | Sends the song link to song.link when you click the menu row, and opens the music service you pick in your browser |
| Soundboard Cloner | Downloads the sound you copy from Discord and uploads it to the server you pick. No other service is contacted |
| Spotify Controls | Uses the Spotify account connected to Discord and asks Spotify every few seconds what you are playing. Button presses are sent to Spotify |
| Spotify Share Commands | Asks Spotify what you are playing when you use a command, through the Spotify account connected to Discord |
| Theme Library | When you open it, loads the theme list and pictures from an outside theme website. Using a theme downloads it from there and can load parts of it from other websites |
| Translate | Sends the text of a message to Google or Kagi when you translate it. In channels you list, every new message is sent by itself, yours too. If Kagi has no token or its limit is reached, the text goes to Google |
| USRBG | When you open the Banner tab, loads the banner list and that person's banner from USRBG, which can see whose banner you look at |
| Voice Messages | Uploads the audio file you pick to Discord and sends it as a voice message. No other service is contacted |
| Wiki Search | Sends the topic you look up to Wikipedia |
| ZIP Preview | Downloads parts of a ZIP file from Discord by itself when one is shown in a chat, to list what is inside. Nothing is uploaded |

## Other plugins with a note

| Plugin | What it does |
| --- | --- |
| Account Guard | Saves your username and a fingerprint of your email and phone number on this PC to notice changes |
| Account Stats | Saves one snapshot of these numbers per day on this PC |
| Activity Log | Saves the names and activities of your friends with times on this PC, up to 600 entries |
| App Access Watch | Checks your authorized apps at Discord about every 30 minutes and keeps the list on this PC |
| Auto Delete Sent | Permanently deletes messages you send in the chats where you turn it on. Deleted messages can't be brought back |
| Auto Dnd While Playing | Changes the status of your account by itself when a game starts and ends. If Discord closes during a game, the status stays changed |
| Avatar History | Saves the user ID and avatar ID of up to 20,000 people you come across on this PC |
| Better Sessions | Keeps the names you give your devices and which logins you have seen on this PC |
| Block Evasion Alert | Keeps the IDs of people it already warned you about on this PC |
| Call Recap | Saves your last 30 call recaps on this PC, with the names of the people you were with and the times |
| Channel History | Saves channel changes with server and channel names on this PC, for 30 days unless you change it |
| Connection Watch | Saves the names of your linked accounts on this PC to notice changes |
| Copycat Alert | Saves the names of the people it finds on this PC, up to 200 |
| Custom Idle | Others see you as online even when you are away |
| Custom Rpc | Everyone who can see your activity sees the text, pictures and buttons you enter |
| Discord Time | Saves which servers and DMs you spend time in on this PC |
| DM Stats | Saves names, message counts, reply times and call times for up to 200 people on this PC. Message text is not saved |
| Dox Alert | Reads your email and phone number from Discord to look for them. They stay on this PC |
| Early Access | Unfinished Discord features can be buggy. If something breaks, turn this off and restart Discord |
| Emoji Stats | Counts your emojis on this PC. It keeps no messages |
| Fake Activity | Shows others an activity you are not really doing |
| Fake Presence | Changes the real status setting of your account while it is on. Switch it off before you disable the plugin, or the status stays |
| Fake Typing | While it is on, your account keeps sending typing signals to the chats you picked |
| Friend Request Filter | Declines matching friend requests by itself. The last 100 are listed on this PC with name and reason |
| Game Idler | Shows everyone a game you are not playing for as long as the plugin is on |
| Game Stats | Saves which games you and your friends play and for how long on this PC, for 30 days |
| GIF History | Saves links to the last 120 GIFs you send on this PC |
| Hidden Chats | Hidden chats aren't encrypted, turning this plugin off shows them again. While hidden, it clears Discord's image cache and removes their IDs from Discord's log files and analytics |
| I Remember You | Saves on this PC a list of your friends, the people in your DMs and everyone who mentions you or replies to you |
| Invisible Chat | The hiding is simple and not strong encryption, and anyone with this plugin can open messages hidden with the default password. Your saved passwords are kept as plain text on this PC, so never use a real one |
| Join Then DM Alert | Keeps the IDs of people it already warned you about on your PC, so it warns only once |
| Keyword Notify | Saves the last 50 matches on this PC, with the author and the start of the message. If you turn on Catch up, it also searches your servers by itself with your account |
| Last Seen | Saves on this PC when people you come across were last online |
| Local Time Presence | Shows your local time on your Discord profile, so others can tell your time zone |
| Mention Stats | Saves who mentioned you, how often and where on this PC. The text is not saved |
| Message Logger | Keeps deleted and edited messages of other people while Discord runs. They are only saved on this PC if you turn on Keep history across restarts |
| Message Stats | Saves how many messages you send per day, hour, server and channel on this PC. The text is not saved |
| Mod Impostor Check | Saves on this PC which accounts it marked as fake moderators |
| Music Feed | Saves the last 400 songs your friends listened to on this PC |
| My Voice Time | Saves how long you were in which voice channel on this PC, for the last 60 days |
| Name History | Saves the names of people you come across on this PC |
| New Guild Settings | When you join a server, changes that server's notification settings on your Discord account by itself |
| New Member Check | Saves the last 200 people who joined servers you own or picked on this PC, with their names and warning signs |
| Online Patterns | Saves on this PC at which times your friends were online, for the last 28 days |
| Payment Detail Watch | Saves who sent you payment details and a fingerprint of each on this PC, not the details themselves |
| Ping Inbox | Saves your last 300 mentions, replies and direct messages on this PC, with the sender and up to 200 characters of each |
| Purchase Alert | Reads your purchases and payment methods from Discord every 15 minutes. Only their IDs are saved on this PC |
| Raid Alert | Saves the last 20 waves of joins on this PC, with up to 12 names each |
| RAM Saver | Restarts Discord by itself while it is in the background and uses over 1000 MB, at most once an hour and never during a call. You can turn this off |
| Reaction Stats | Saves who reacted to your messages and with which emoji on this PC |
| Relationship Notifier | Saves your friends, servers and groups on this PC to notice when one is gone, even after a restart |
| Reply Edit Watch | Saves up to 300 messages you replied to on this PC, so it can notice edits |
| Rpc Rotation | Changes the activity on your profile by itself, using the lines you write |
| Rpc Stats | Others can see your message count on your profile. Only the count is saved on this PC |
| Server Activity | Saves how many messages people write in your servers on this PC, not the text |
| Server Growth | Saves the member count of your servers every day on this PC |
| Shared By | Opens the link you click in your browser |
| Shared Songs | Opens the link you click in your browser |
| Split Large Messages | Sends a long message as several messages in a row by itself |
| Status History | Saves your friends' custom statuses on this PC |
| Status Schedule | Changes your Discord status by itself at the times you set |
| Status While Active | Changes your Discord status by itself when you join or leave voice |
| Stranger Group Guard | If you choose to leave, it leaves group chats by itself when a stranger adds you |
| Stream History | Saves who streamed, where and when on this PC |
| Stream Stats | Saves who watched your streams and for how long on this PC |
| Unsent Typing Log | Saves who typed to you in DMs without sending, on this PC |
| Visibility Log | Saves when you were online, idle or invisible, on this PC |
| Voice Activity | Saves who was in voice in your servers and for how long, on this PC |
| Voice Rush Hours | Saves how many people are in voice in your servers at each hour, on this PC. No names are saved |
| Voice Stats | Saves how long you were in voice with each person, on this PC |
| Voice Timeline | Saves your last 40 voice calls on this PC: who was there and when they muted, streamed, used their camera or left |

The other 300 plugins have no web access, so they can't contact any site other than Discord.
