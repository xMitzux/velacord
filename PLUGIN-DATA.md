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
| Emoji Style | Only when you pick Apple, downloads the Apple emoji pictures (about 20 MB) once, straight from jsDelivr (cdn.jsdelivr.net). jsDelivr sees your IP address, Velacord does not. The pictures are saved on this PC. They belong to Apple and are for personal use only. Nothing else is sent |
| Expression Manager | Downloads the emoji or sticker from Discord when you copy it, then uploads it to the server you picked. It uses no other site |
| Fake Nitro | Nitro features are only unlocked in the app, so Discord can still limit them on its side. Emojis and stickers go out as links or image files and sounds as files, sent as messages from your account. For a file, the plugin downloads it from Discord and uploads it to the chat again. Profile extras you save are added to your real bio as invisible characters. Custom avatars and banners load from Imgur, which sees your IP address, so they stay off until you turn them on. Your theme, your camera background, the extras you have seen with the IDs of those people, and the IDs of people whose extras you hid are saved on this PC |
| File Author Check | Downloads the PDF or Office file you just sent from Discord by itself to check it on your PC. Nothing is uploaded |
| File Hash | Only when you press Look up on VirusTotal, opens virustotal.com in your browser with the file's fingerprint. The file itself is never uploaded |
| File Upload | Sends the file you pick with /upload, and the token or password you entered, to the service you chose: your Zipline, nest.rip or your WebDAV storage. Use addresses that start with https, otherwise they travel unprotected |
| Fix Embeds | Changes X, Instagram and TikTok links you send to mirror sites run by others, like fixupx.com. Those sites see the link when Discord loads the preview or someone clicks it |
| Font Changer | Only when you add a font from a link, downloads it straight from Google Fonts or the link you paste. They see your IP address, Velacord does not. The font is saved on this PC and added to your Windows fonts, so other programs can use it too. Nothing else is sent |
| GIF Collections | Opening your collections can load the GIFs straight from the site they are on, like Tenor or Giphy. Saves your collections with the GIF links on this PC |
| GIF Names | Naming a GIF or opening the library can load the GIFs straight from the site they are on, like Tenor or Giphy. Saves the names you give with the GIF links on this PC |
| GIF Provider Switcher | With Tenor or Giphy picked, sends your GIF searches and your language there and asks them for popular GIFs when you open the GIF picker. Tenor is the default. The keys for both are built into the plugin and the same for everyone. Klipy is Discord's own search |
| GitHub Repos | Sends the GitHub name or ID linked on someone's profile to api.github.com when you open GitHub for that person |
| Global Badges | Only if you turn on your own Velacord badge, tells velacord.dev your Discord ID so others can see it. To show badges it sends the IDs of people on your screen to velacord.dev, and downloads the list of community badges from an external badge service. That service sees your IP address, but not whose profile you open. The badge pictures load from the sites that host them, and those see your IP address and which picture was loaded. The badge list, and a key that lets Velacord delete your ID again, are saved on this PC |
| Lag Check | When you press Check now, it opens discord.com and discordstatus.com without your account. Both see your IP address, like with every website. Nothing is saved |
| Link Destination | After you press Check the links, contacts every site the links lead through. Those sites see your IP address. It stops before known IP loggers, but it can't know all of them |
| Message Vault | Saves deleted and edited messages on this PC, from DMs and the servers you pick. Pictures in those chats are downloaded from Discord as they arrive. A link preview picture you open can load from its original site, which then sees your IP address |
| Music Presence | Every 30 seconds sends your Last.fm username and API key to Last.fm to ask what you are listening to, and shows that song on your Discord profile |
| Platform Indicators | Downloads its device icons from velacord.dev, which sees your IP address. No IDs or names are sent |
| Profile Sets | Downloads your avatar from Discord when you save a set and changes your real Discord profile when you switch. The sets stay on your PC |
| Reading List | Saves the links you add, with the sender's name and the message and channel IDs, on this PC. Opens a saved link in your browser when you press Open. It contacts no site by itself |
| Reverse Image Search | Opens the search engine you pick in your browser and gives it the link of the picture: Google, Yandex, Bing, TinEye, SauceNAO or IQDB |
| Save Favorite GIFs | Only if you turn on the only_working option of /savegifs, contacts the website of each favorite GIF to see if its link still works. Those sites see your IP address |
| Shield | Downloads files from your chats by itself to check them, even in chats you haven't opened. They come from Discord. Also looks up invites at Discord and gets a list of scam sites from phish.sinking.yachts every 12 hours. Your messages, links and files are not sent there |
| Song Link | Sends the song link to song.link when you click the menu row, and opens the music service you pick in your browser |
| Soundboard Cloner | Downloads the sound you copy from Discord and uploads it to the server you pick. No other service is contacted |
| Spotify Controls | Uses the Spotify account connected to Discord and asks Spotify every few seconds what you are playing. Button presses are sent to Spotify |
| Spotify Share Commands | Asks Spotify what you are playing when you use a command, through the Spotify account connected to Discord |
| Stream Panel | Starts streams right away, without Discord's preview: everyone in the voice channel can watch. The codec of the picked profile also counts for your camera and for streams you start the normal way. People whose Discord can't play that codec may not see your stream. If you pick a picture, Discord gets it instead of its own preview of your stream, but whoever joins still sees the stream. A picture from a link is loaded once, straight from that website |
| Translate | Sends the text of a message to Google or Kagi when you translate it. In channels you list, every new message is sent by itself, yours too. If Kagi has no token or its limit is reached, the text goes to Google. Google is asked with a key that is built into the plugin, not with your Google account |
| USRBG | When you open Banner, loads the banner list and that person's banner from USRBG, which can see whose banner you look at |
| Voice Messages | Uploads the audio file you pick to Discord and sends it as a voice message. No other service is contacted |
| Wiki Search | Sends the topic you look up to Wikipedia |
| ZIP Preview | Downloads parts of a ZIP file from Discord by itself when one is shown in a chat, to list what is inside. Nothing is uploaded |

## Other plugins with a note

| Plugin | What it does |
| --- | --- |
| Account Guard | Saves your username and a fingerprint of your email and phone number on this PC to notice changes. The fingerprint is not encryption: someone with access to your PC could work out the number or email by trying many |
| Account Stats | Saves one snapshot of these numbers per day on this PC |
| Activity Log | Saves the names and activities of your friends with times on this PC, up to 600 entries |
| App Access Watch | Asks Discord for your authorized apps every 30 minutes by default (you can change it) and keeps the list on this PC |
| Auto Delete Sent | Permanently deletes messages you send in the chats where you turn it on. Deleted messages can't be brought back |
| Auto Dnd While Playing | Changes the status of your account by itself when a game starts and ends. If Discord closes during a game, the status stays changed |
| Avatar History | Saves the user ID and avatar ID of up to 20,000 people you come across on this PC |
| Away Presence | Everyone who can see your activity sees your away reason and when you are back. It replaces your other activity while it shows |
| Better Folders | Saves only its settings on this PC and sends nothing itself. Discord remembers which folders are open, as it does when you click them |
| Better Sessions | Keeps the names you give your devices and which logins you have seen on this PC |
| Birthday Book | Saves the user IDs and birthdays you enter, and which reminders were sent, on this PC |
| Birthday Marks | Saves the user IDs and birthdays you enter, and who you already greeted today, on this PC |
| Block Evasion Alert | Keeps the IDs of people it already warned you about on this PC |
| Bypass Status | Saves the IDs of the people, channels and servers you pick on this PC |
| Call Recap | Saves your last 30 call recaps on this PC, with the names of the people you were with and the times |
| Channel History | Saves channel changes with server and channel names on this PC, for 30 days unless you change it |
| Channel Notes | Saves your notes, with the ID of each channel or server, on this PC |
| Client Side Block | Saves the IDs of the people you hide on this PC. Hiding also removes their messages from the copy of chats that Discord keeps on this PC. Their voice, profile, member list entry and reactions stay visible |
| Connection Watch | Saves the names of your linked accounts on this PC to notice changes |
| Copycat Alert | Saves the names of the people it finds on this PC, up to 200 |
| Custom Commands | Saves the commands you create on this PC |
| Custom Idle | Others do not see that you are away. Discord also treats you as active, so it may not send push messages to your phone while you are away |
| Custom Rpc | Everyone who can see your activity sees the text, pictures and buttons you enter. Saves the start time on this PC, so the time goes on after a restart |
| Discord Lock | This is a screen lock against curious eyes, not encryption: it doesn't protect the files on your PC, Discord without Velacord opens as usual, and desktop notifications still show new messages. Saves a check value of your PIN on this PC, never the PIN itself |
| Discord Time | Saves which servers and DMs you spend time in on this PC |
| DM Categories | Saves your categories, with the IDs of the DMs in them, on this PC |
| DM Stats | Saves names, message counts, reply times and call times for up to 200 people on this PC. Message text is not saved |
| Dox Alert | Reads your email and phone number from Discord to look for them. They are only kept while Discord runs. Saves a list of past alerts, with the name and ID of the poster and a message link, on this PC |
| Early Access | Unfinished Discord features can be buggy. If something breaks, turn this off and restart Discord |
| Edit Users | Saves the nicknames you give, with the IDs of the people, on this PC |
| Emoji Stats | Counts your emojis on this PC. It keeps no messages |
| Experiments | Experiments can break parts of Discord. Your overrides are saved on this PC |
| Fake Activity | Shows others an activity you are not really doing |
| Fake Deafen | While it is on, others in your voice channel see you as deafened, but you still hear them, and they hear you unless you mute yourself |
| Fake Live | While it is on, others see you streaming, but they only see your text. The hotkey works in all apps, also in games, and is active right after you install the plugin |
| Fake Presence | Changes the real status setting of your account while it is on, and takes your custom status away for that time if it should be hidden. Switch it off before you disable the plugin, or it stays that way |
| Fake Typing | While it is on, your account keeps sending typing signals to the chats you picked |
| Focus Servers | While focus is on, saves the IDs of your servers on this PC so they can come back |
| Follow User | While you follow someone, it joins voice channels for you, with your microphone on if you aren't muted. It only takes you out of a call if you were in it with that person or alone. It ends when you press Stop following, switch accounts or close Discord. Saves nothing |
| Friend Anniversaries | Saves the IDs of friends you were already reminded about on this PC |
| Friend Request Filter | Declines matching friend requests by itself. The last 100 are listed on this PC with name and reason |
| Game Activity Toggle | Only hides what Discord on this PC shows. Your phone or console can still show a game. Remembers on this PC what you picked and if it is hidden |
| Game Idler | Shows everyone a game you are not playing for as long as the plugin is on. Saves the start time on this PC, so the time goes on after a restart |
| Game Stats | Saves which games you and your friends play and for how long on this PC, for 30 days |
| Get Past Voice Blocks | Sends two tiny empty packets to the Discord voice server of each call you join, right before Discord's own. Nothing is saved and nothing goes anywhere else |
| GIF History | Saves links to the last 120 GIFs you send on this PC |
| Glass UI | Saves your look, a copy of your picture and the colors of your Discord theme on this PC and sends nothing. It gets those colors from Velacord and has no access to your messages or your account. If you use another theme plugin too, the one you changed last is shown |
| Hidden Chats | Hidden chats aren't encrypted. The PIN only locks the screen, it does not protect your files, and turning this plugin off shows everything again. While hidden, it clears Discord's image cache and removes their IDs from Discord's log files and analytics. It saves a check value of your PIN and a code for each hidden chat on this PC |
| Hide Media | Saves the IDs of the messages whose media you hide on this PC |
| Hide Servers | Saves the IDs of the servers you hide on this PC |
| Highlight People | Saves the IDs of the people you pick on this PC |
| I Remember You | Saves on this PC a list of your friends, the people in your DMs and everyone who mentions you or replies to you |
| Ignore Calls | Saves the IDs of the chats whose calls you silence on this PC |
| Invisible Chat | The hiding is simple and not strong encryption, and anyone with this plugin can open messages hidden with the default password. Your saved passwords are kept as plain text on this PC, so never use a real one |
| Join Then DM Alert | Before it warns you, it asks Discord whether that chat already had an earlier message, so old chats stay quiet. Keeps the IDs of people it already warned you about on your PC, so it warns only once |
| Keep Current Channel | Saves the channel you were last in on this PC |
| Keyword Notify | Saves the last 50 matches on this PC, with the author and the start of the message. If you turn on Catch up, it also searches your servers by itself with your account |
| Last Seen | Saves on this PC when people you come across were last online |
| Local Time Presence | Shows your local time on your Discord profile, so others can tell your time zone |
| Lurk Mode | Saves the IDs of the servers you pick on this PC |
| Mention Stats | Saves who mentioned you, how often and where on this PC. The text is not saved |
| Message Cleaner | Permanently deletes your own messages in the chat where you run /cleanup. Deleted messages can't be brought back |
| Message Collections | Saves the text, author name and place of each message you save on this PC |
| Message Logger | Keeps deleted and edited messages of other people while Discord runs. They are only saved on this PC if you turn on Remember it after a restart |
| Message Notifier | Saves the IDs of the people you pick on this PC |
| Message Stats | Saves how many messages you send per day, hour, server and channel on this PC. The text is not saved |
| Mod Impostor Check | Saves on this PC which accounts it marked as fake moderators |
| Music Feed | Saves the last 400 songs your friends listened to on this PC |
| My Voice Time | Saves how long you were in which voice channel on this PC, for the last 60 days |
| Name History | Saves the names of people you come across on this PC |
| New Guild Settings | When you join a server, changes that server's notification settings on your Discord account by itself |
| New Member Check | Saves the last 200 people who joined servers you own or picked on this PC, with their names and warning signs |
| No Blocked Messages | Reads your block list from Discord and saves the IDs of blocked and ignored people on this PC. Deletes their messages from the message cache on this PC. Nothing is sent anywhere |
| No Reply Mention | Saves the IDs of the people and roles you pick on this PC |
| Online Alerts | Saves the IDs of the people you pick with a right click on this PC. Nothing is sent anywhere |
| Online Patterns | Saves on this PC at which times your friends were online, for the last 28 days |
| Payment Detail Watch | Saves who sent you payment details and a fingerprint of each on this PC, not the details themselves |
| Permissions Viewer | Asks Discord who has a role when you open its members. It changes nothing, and nothing is saved or sent anywhere else |
| Ping Inbox | Saves your last 300 mentions, replies and direct messages on this PC, with the sender and up to 200 characters of each |
| Purchase Alert | Reads your purchases and payment methods from Discord every 15 minutes by default. Only their IDs are saved on this PC |
| Quest Completer | Tells Discord from your account that you watched the video, played the activity or played the game, even though you didn't. For game quests everyone sees the game on your profile. It starts on its own as soon as you turn the plugin on, and only works on that account until you press Start on another one. It never accepts a quest and never claims a reward. Saves the ID of the account on this PC. Nothing goes to other services. Discord doesn't allow this and can suspend the account |
| Questify | Saves your quest list and progress on this PC. It reads what Discord loads, and asks Discord for your quest list when you press Update list. It only asks by itself if you turn that on in the /quests window or in the settings. It never accepts, plays, watches, finishes or claims a quest for you. Reading what Discord loads needs the permission to write to Discord, but it writes nothing |
| Raid Alert | Saves the last 20 waves of joins on this PC, with up to 12 names each |
| RAM Saver | Restarts Discord by itself while it is in the background and still uses more than the Restart limit (1000 MB by default) after a cleanup, at most once an hour and never during a call. Set the limit to 0 to turn this off |
| Reaction Stats | Saves who reacted to your messages and with which emoji on this PC |
| Read All | Marks all your servers as read on your Discord account when you press the button, so your other devices show them as read too. Saves the IDs of channels you can't open on this PC |
| Reading Marks | Saves up to 300 marks on this PC, each with the sender's name and the first 140 characters of the message |
| Relationship Notifier | Saves your friends, servers and groups on this PC to notice when one is gone, even after a restart |
| Reply Edit Watch | Saves the text and sender of up to 300 messages you replied to, for 3 days, on this PC, so it can notice edits |
| Rpc Rotation | Changes the activity on your profile by itself, using the lines you write. Saves the start time on this PC, so the time goes on after a restart |
| Rpc Stats | Others can see your message count on your profile. Only the count is saved on this PC |
| Security Sounds | Saves the kinds of devices your account signed in on, like Windows or Android, on this PC. Nothing is sent anywhere |
| Server Activity | Saves how many messages people write in your servers on this PC, not the text |
| Server Growth | Saves the member count of your servers every day on this PC |
| Session Notifier | Asks Discord for your signed-in devices every 20 minutes by default and right away when Discord reports a new session, only for the account you have open. Saves their session IDs and the device kinds, without places, on this PC |
| Shared By | Opens the link you click in your browser |
| Shared Songs | Opens the link you click in your browser |
| Show Hidden Channels | Changes the channel data Discord keeps on this PC so locked channels show, and keeps the original on this PC to undo it. Also remembers there which channels you hid yourself. When you click a locked voice channel, it opens that channel's page instead of joining. The channels are hidden again when you turn the plugin off or remove it. Sometimes asks Discord for a server's channel list again, but changes nothing there |
| Silence Users | Saves the IDs of the people you silence with a right click on this PC. Nothing is sent anywhere |
| Split Large Messages | Sends a long message as several messages in a row by itself |
| Status History | Saves your friends' custom statuses on this PC |
| Status Schedule | Changes your Discord status by itself at the times you set |
| Status While Active | Changes your Discord status by itself when you join or leave voice |
| Stranger Group Guard | If you choose to leave, it leaves group chats by itself when a stranger adds you. Saves the IDs of the groups it kept quiet on this PC |
| Stranger Info | Asks Discord for the profile of people who are not your friends, to count servers and friends you share. Nothing is saved |
| Stranger Link Lock | Saves the IDs of the people whose links you unlocked, up to 3000, on this PC. Nothing is sent anywhere |
| Stream History | Saves who streamed, where and when on this PC |
| Stream Stats | Saves who watched your streams and for how long on this PC |
| Theme Studio | Saves your themes and a copy of your pictures on this PC and sends nothing. A theme file you save to share holds your pictures too. If another plugin changes colors or fonts too, the one you changed last is shown |
| Timezones | Saves the time zones you set for people, with their user IDs, on this PC |
| Unsent Typing Log | Saves who typed to you in DMs without sending, on this PC |
| User Messages Pronouns | Asks Discord for the profile of people whose messages you see, at most 40 an hour, to read their pronouns. Nothing is saved, it is forgotten when Discord closes. Turn off Look up pronouns to stop this |
| Valid User | Asks Discord for the profile of people who are mentioned but not loaded yet, and adds their names to the messages Discord keeps on this PC |
| Visibility Log | Saves when you were online, idle or invisible, on this PC |
| Voice Activity | Saves who was in voice in your servers and for how long, on this PC |
| Voice Replay | Keeps the last 30 seconds of your calls in memory (15 seconds to 5 minutes, you pick): everything Discord plays and your microphone while you aren't muted (never with push to talk). It makes a file only when you save, in your Music folder or a folder you pick. Leaving the call clears the memory. Nothing is sent anywhere. Nobody in the call is told, and in many countries you need their okay first |
| Voice Rush Hours | Saves how many people are in voice in your servers at each hour, on this PC. No names are saved |
| Voice Stats | Saves how long you were in voice with each person, on this PC |
| Voice Timeline | Saves your last 40 voice calls on this PC: who was there and when they muted, streamed, used their camera or left |
| Wallet Lookalike Guard | Saves the first and last characters and a fingerprint of up to 500 wallet addresses you sent, on this PC. Nothing is sent anywhere |

The other 259 plugins have no web access, so they can't contact any site other than Discord.
