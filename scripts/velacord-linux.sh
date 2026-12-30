#!/bin/sh
# Installs Velacord for Discord Phoenix on Linux.
#
#   curl -fsSL https://assets.velacord.dev/plugins/velacord-linux.sh | sh
#   curl -fsSL https://assets.velacord.dev/plugins/velacord-linux.sh | sh -s -- [options] [Discord's AppImage or program]
#
#   --channel stable|prerelease   which updates Velacord gets
#   --no-runtime                  start Discord without plugins
#   --uninstall                   remove Velacord, keep Discord, your login and your settings
#   --launcher-only               rewrite the launcher and the menu entries, download nothing
#
# Velacord gets its own folder, a menu entry and the command `velacord`.
# Discord's own files are never changed.
set -eu

main() {
   site=${VELACORD_SITE:-https://assets.velacord.dev}
   channel=${VELACORD_CHANNEL:-}
   data=${XDG_DATA_HOME:-$HOME/.local/share}
   home=$data/velacord
   shortcut=$HOME/.local/bin/velacord
   icon=$data/icons/hicolor/scalable/apps/velacord.svg
   entry=$data/applications/com.discord.libdiscord.desktop
   safe_entry=$data/applications/velacord-gate-only.desktop
   first_entry=$data/applications/velacord.desktop
   start_options= refresh=

   while [ $# -gt 0 ]; do
      case $1 in
         --uninstall)
            uninstall
            return
            ;;
         --no-runtime | --gate-only) start_options=' --no-runtime' ;;
         --launcher-only) refresh=1 ;;
         --channel=*) channel=${1#*=} ;;
         --channel)
            channel=${2-}
            [ $# -lt 2 ] || shift
            ;;
         *) break ;;
      esac
      shift
   done
   check_choices

   discord=${1-}
   if [ -z "$discord" ]; then
      discord=$(choose "$(find_discords)")
      [ -n "$discord" ] || no_discord
   elif [ ! -f "$discord" ]; then
      stop "There is no file at $discord. Give the path of Discord Phoenix's AppImage:" \
         "  $(again) /path/to/Discord.AppImage"
   fi
   discord=$(realpath "$discord")
   [ -x "$discord" ] || chmod +x "$discord"
   echo "Discord Phoenix: $discord"
   read_program

   mkdir -p "$home" "${entry%/*}" "${icon%/*}"
   if [ -n "$refresh" ] && grep -qs '^Exec=.* --no-runtime' "$entry" "$first_entry"; then
      start_options=' --no-runtime'
   fi
   write_launcher
   remember_installer "$0"
   link_shortcut
   write_menu

   if [ -n "$refresh" ]; then
      echo "Velacord's launcher is the newest one."
      return
   fi
   echo "Downloading Velacord${channel:+ ($channel)}..."
   VELACORD_CHANNEL=$channel "$home/velacord" --update ||
      stop "Velacord isn't complete yet. Run the installer again."
   echo "Velacord is installed. Open \"Velacord\" from your app menu."
   echo "It starts the Discord at $discord. If you move that file, run the installer again."
}

stop() {
   printf '%s\n' "$@" >&2
   exit 1
}

again() { echo "curl -fsSL $site/plugins/velacord-linux.sh | sh -s --"; }

no_discord() {
   stop "There is no Discord Phoenix on this computer yet. This installs it together with Velacord:" \
      "  curl -fsSL $site/plugins/install-discord.sh | sh" \
      "" \
      "Do you have Discord's AppImage already? Then give its path:" \
      "  $(again) /path/to/Discord.AppImage"
}

check_choices() {
   case $channel in
      '' | stable | prerelease) ;;
      *) stop "Velacord has no channel '$channel', only stable and prerelease." ;;
   esac
   case $site/ in
      https://*) protocol=https ;;
      http://127.0.0.1[:/]* | http://localhost[:/]*) protocol=http ;;
      *) stop "VELACORD_SITE must start with https:// or be a server on this computer, not $site" ;;
   esac
   case $home in
      *[[:space:]:\"\'\$\`\\]*)
         stop "Velacord can't live in $home. Set XDG_DATA_HOME to a folder without spaces, colons and quotes."
         ;;
   esac
}

uninstall() {
   discord=$(sed -n "s/^discord='\(.*\)'$/\1/p" "$home/velacord" 2>/dev/null | head -n 1)
   ! is_our_shortcut || rm -f "$shortcut"
   rm -rf "$home"
   rm -f "$entry" "$safe_entry" "$first_entry" "$icon" \
      "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/velacord.desktop"
   refresh_menu
   echo "Velacord is removed. Discord and your login stay."
   settings=${LIBDISCORD_DATA_DIR:-$data/discord-phoenix}/velacord
   [ ! -d "$settings" ] || echo "Your Velacord settings are still in $settings. Delete that folder if you don't need them."
   [ ! -x "$discord" ] || echo "Discord itself starts with: $discord"
}

is_release() {
   case $1 in
      *[!0-9.]* | *.*.*.* | .* | *. | *..*) return 1 ;;
      *.*.*) ;;
      *) return 1 ;;
   esac
}

find_discords() {
   {
      command -v discord-phoenix || :
      command -v DiscordDevelopment || :
      for name in discord-phoenix DiscordDevelopment; do
         echo "$HOME/.local/opt/discord-phoenix/bin/$name"
      done

      set --
      for folder in "$PWD" "$HOME/Applications" "$HOME/AppImages" "$HOME/Downloads" "$HOME/Desktop"; do
         for file in "$folder"/*[Dd]iscord*.AppImage; do
            [ ! -f "$file" ] || set -- "$@" "$file"
         done
      done
      [ $# = 0 ] || ls -t "$@"

      for folder in ${DISCORD_USER_DATA_DIR:+"$DISCORD_USER_DATA_DIR"} ${XDG_CONFIG_HOME:+"$XDG_CONFIG_HOME"} "$HOME/.config"; do
         for name in discord discordcanary discordptb discorddevelopment; do
            for build in "$folder/$name"/phoenix-*; do
               ! is_release "${build##*/phoenix-}" || program_in "$build"
            done
         done
      done
   } 2>/dev/null | while IFS= read -r file; do
      [ ! -f "$file" ] || realpath "$file"
   done | awk '!known[$0]++'
}

program_in() {
   for name in bin/discord-phoenix bin/DiscordDevelopment Discord DiscordCanary DiscordPTB DiscordDevelopment; do
      if [ -f "$1/$name" ] && [ -x "$1/$name" ]; then
         echo "$1/$name"
         return
      fi
   done
}

choose() {
   at=1
   if [ "$(printf '%s\n' "$1" | wc -l)" -gt 1 ] && { true <>/dev/tty; } 2>/dev/null; then
      exec 3<>/dev/tty
      pick "$1" || exit 1
   fi
   printf '%s\n' "$1" | sed -n "${at}p"
}

pick() {
   last=$(printf '%s\n' "$1" | wc -l)
   echo "There is more than one Discord Phoenix. Which one? (arrow keys, then Enter)" >&3
   before=$(stty -g <&3)
   trap close_keys EXIT
   trap 'exit 130' INT TERM
   stty -icanon -echo min 1 time 0 <&3
   printf '\033[?25l' >&3
   while :; do
      row=0
      printf '%s\n' "$1" | while IFS= read -r line; do
         row=$((row + 1))
         if [ "$row" -eq "$at" ]; then
            printf '\033[1;36m> %s\033[0m\033[K\n' "$line"
         else
            printf '  %s\033[K\n' "$line"
         fi
      done >&3
      case $(read_key) in
         up) [ "$at" -eq 1 ] || at=$((at - 1)) ;;
         down) [ "$at" -eq "$last" ] || at=$((at + 1)) ;;
         enter) return 0 ;;
         leave) return 1 ;;
      esac
      printf '\033[%dA' "$last" >&3
   done
}

read_byte() { dd bs=1 count=1 <&3 2>/dev/null | od -An -tx1 | tr -d ' \n'; }

read_key() {
   case $(read_byte) in
      0a | 0d) echo enter ;;
      6b) echo up ;;
      6a) echo down ;;
      71 | '') echo leave ;;
      1b)
         stty min 0 time 1 <&3
         case $(read_byte)$(read_byte) in
            5b41 | 4f41) echo up ;;
            5b42 | 4f42) echo down ;;
            '') echo leave ;;
         esac
         stty min 1 time 0 <&3
         ;;
   esac
}

close_keys() {
   stty min 0 time 0 <&3
   dd bs=4096 count=1 <&3 >/dev/null 2>&1
   stty "$before" <&3
   printf '\033[?25h' >&3
}

read_program() {
   head=$(od -An -v -tx1 -N20 "$discord" 2>/dev/null | tr -d ' \n')
   case $head in
      7f454c46????????????????????????????3e00) machine=x86_64 ;;
      7f454c46????????????????????????????b700) machine=aarch64 ;;
      7f454c46*) machine=other ;;
      *) machine=$(uname -m) ;;
   esac
   case $machine in
      x86_64 | amd64) platform=linux-x86_64 ;;
      aarch64 | arm64) platform=linux-aarch64 ;;
      *) stop "Velacord runs on x86-64 and arm64. $discord is for another processor." ;;
   esac

   runner=
   case $head in
      ????????????????414901* | ????????????????414902*) ;;
      *) return 0 ;;
   esac
   if [ -e /etc/NIXOS ] || grep -qsx 'ID=nixos' /etc/os-release; then
      runner=$(command -v appimage-run) ||
         stop "NixOS needs appimage-run to start Discord's AppImage. Add pkgs.appimage-run to your packages" \
            "or turn on programs.appimage, then run this again."
      echo "It starts through $runner"
   fi
}

quoted() { printf "'%s'" "$(printf %s "$1" | sed "s/'/'\\\\''/g")"; }

write_launcher() {
   draft=$home/velacord.$$
   {
      echo '#!/bin/sh'
      echo "home=$(quoted "$home")"
      echo "site=$(quoted "$site")"
      echo "discord=$(quoted "$discord")"
      echo "platform=$platform"
      echo "protocol=$protocol"
      echo "runner=$(quoted "$runner")"
      launcher
   } >"$draft"
   chmod 755 "$draft"
   mv -f "$draft" "$home/velacord"
}

launcher() {
   cat <<'LAUNCHER'
settings=${LIBDISCORD_DATA_DIR:-${XDG_DATA_HOME:-$HOME/.local/share}/discord-phoenix}/velacord
loader=$home/libphoenix.so
file=libphoenix-$platform.so
update= waiting= problem=
[ "${1-}" != --update ] || update=1

stop() {
   echo "$1" >&2
   exit 1
}

tell() {
   echo "$1" >&2
   ! command -v notify-send >/dev/null 2>&1 || notify-send -a Velacord Velacord "$1"
}

get() { curl -fsSL --proto "=$protocol" --proto-redir =https "$@" 2>/dev/null; }

crc_of() { gzip -c <"$1" | tail -c 8 | od -An -N4 -tu4 | tr -d ' \n'; }

facts() {
   awk '
      function note() {
         if (value != "") print path name "\t" value
         value = ""
      }
      {
         rest = $0
         while (match(rest, /"([^"\\]|\\.)*"|[][{}:,]|[^][{}:," \t\r]+/)) {
            part = substr(rest, RSTART, RLENGTH)
            rest = substr(rest, RSTART + RLENGTH)
            if (part == ":") { name = value; value = "" }
            else if (part == "{") { paths[++deep] = path; names[deep] = name; path = path name "/"; name = "" }
            else if (part == "}") { note(); path = paths[deep]; name = names[deep--] }
            else if (part == "," || part == "]") note()
            else if (part != "[") { gsub(/^"|"$/, "", part); value = part }
         }
      }'
}

fact() { printf '%s\n' "$1" | awk -F '\t' -v path="$2" '$1 == path && !found++ { print $2 }'; }

setting() { sed -n "s/^ *$1 *= *//p" "$settings/launcher.conf" 2>/dev/null | tail -n 1 | tr -d ' \r'; }

installed() { cat "$home/version" 2>/dev/null; }

is_build() {
   case $1 in
      '' | *[!0-9.]* | .* | *.) return 1 ;;
   esac
}

newer() {
   awk -v one="$1" -v two="$2" 'BEGIN {
      parts = split(one, a, "."); others = split(two, b, ".")
      if (others > parts) parts = others
      for (i = 1; i <= parts; i++) if (a[i] + 0 != b[i] + 0) exit !(a[i] + 0 > b[i] + 0)
      exit 1
   }'
}

choose_channel() {
   channel=$(setting channel)
   [ "$channel" = prerelease ] || channel=stable
   case ${VELACORD_CHANNEL:-$channel} in
      "$channel") ;;
      stable | prerelease)
         channel=$VELACORD_CHANNEL
         mkdir -p "$settings" && {
            grep -v '^ *channel *=' "$settings/launcher.conf" 2>/dev/null
            echo "channel=$channel"
         } >"$settings/launcher.conf.$$" && mv -f "$settings/launcher.conf.$$" "$settings/launcher.conf"
         ;;
      *) echo "Velacord has no channel '$VELACORD_CHANNEL', so it stays on $channel." >&2 ;;
   esac
   unset VELACORD_CHANNEL
   base=$site
   [ "$channel" = stable ] || base=$site/$channel
   case $(installed) in
      *-pre.*) current=prerelease ;;
      *) current=stable ;;
   esac
}

ask_site() {
   list= version=
   [ -z "$automatic$update" ] && [ -f "$loader" ] && [ "$current" = "$channel" ] && return
   list=$(get --max-time 5 "$base/version.json" | facts)
   version=$(fact "$list" /loader)
}

renew_launcher() {
   crc=$(fact "$list" /launcher_crcs/velacord-linux.sh)
   if [ -z "$crc" ] || [ "$crc" = "$(cat "$home/installer.crc" 2>/dev/null)" ]; then return; fi
   script=$(mktemp "$home/installer.XXXXXX") || return
   if get --max-time 30 -o "$script" "$base/plugins/velacord-linux.sh" &&
      [ "$(crc_of "$script")" = "$crc" ] && [ "$(head -c 9 "$script")" = '#!/bin/sh' ] &&
      VELACORD_SITE=$site sh "$script" --launcher-only "$discord" >/dev/null 2>&1; then
      rm -f "$script"
      export VELACORD_SELF_UPDATED=1
      exec "$home/velacord" "$@"
   fi
   rm -f "$script"
}

follow_discord() {
   case $discord in
      */phoenix-[0-9]*/*) ;;
      *) return ;;
   esac
   folder=${discord%/phoenix-[0-9]*/*}
   program=${discord#"$folder"/phoenix-*/}
   newest=
   for candidate in "$folder"/phoenix-*.*.*; do
      number=${candidate##*/phoenix-}
      case $number in *.*.*.*) continue ;; esac
      is_build "$number" && [ -e "$candidate/$program" ] || continue
      if [ -z "$newest" ] || newer "$number" "$newest"; then newest=$number; fi
   done
   [ -z "$newest" ] || discord=$folder/phoenix-$newest/$program
}

staged() {
   [ -n "$ours" ] || return
   for folder in "$ours.update"/*; do
      case $folder in *.partial) continue ;; esac
      if [ -f "$folder/.install-discord" ] && [ -x "$folder${discord#"$ours"}" ]; then
         echo "$folder"
         return
      fi
   done
}

know_build() {
   ours=${discord%/bin/*}
   [ "$ours" != "$discord" ] && [ -f "$ours/.install-discord" ] || ours=
   if [ -n "$ours" ]; then
      next=$(staged)
      build=$(cat "${next:-$ours}/.install-discord" 2>/dev/null)
   else
      seen=$(cat "$settings/discord-build" 2>/dev/null)
      build=
      [ "${seen%% *}" != "$(stat -Lc %s-%Y "$discord" 2>/dev/null)" ] || build=${seen#* }
   fi
   is_build "$build" || build=
}

choose_loader() {
   source=$base/plugins/$file
   crc=$(fact "$list" "/loader_crcs/$file")
   if [ -z "$build" ] || [ -z "$version" ]; then return; fi
   release=$(fact "$list" "/discord_loaders/$build/release")
   older=$(fact "$list" "/discord_loaders/$build/version")
   older_crc=$(fact "$list" "/discord_loaders/$build/crcs/$platform")
   case $release$older in *[!A-Za-z0-9.-]*) return ;; esac
   case $release:$older:$older_crc in
      v[0-9]*:?*:[0-9]*)
         source=$site/loaders/$release/$file
         version=$older crc=$older_crc
         return
         ;;
   esac

   if [ -z "$ours" ] || [ "$current" != "$channel" ] || [ "$version" = "$(installed)" ] ||
      ! grep -qaF 'velacord-fetches-discord;' "$loader" 2>/dev/null; then
      return
   fi
   pinned=$(fact "$(get --max-time 5 "$base/discord.json" | facts)" "/distros/$platform/version")
   if is_build "$pinned" && newer "$pinned" "$build"; then
      echo "Velacord $(installed) stays until Discord $pinned is downloaded." >&2
      waiting=1
   fi
}

install_loader() {
   draft=$(mktemp "$loader.XXXXXX") || return
   seconds=60
   if [ -n "$update" ] || [ ! -f "$loader" ]; then seconds=3600; fi
   if ! get --connect-timeout 15 --speed-limit 1000 --speed-time 30 --max-time "$seconds" -o "$draft" "$source" ||
      [ -z "$crc" ] || [ "$(crc_of "$draft")" != "$crc" ]; then
      problem="The download of Velacord broke off or is damaged. Nothing was changed."
   elif [ -d "$home/version" ] || ! echo "$version" >"$draft.version" ||
      ! mv -f "$draft" "$loader" || ! mv -f "$draft.version" "$home/version"; then
      problem="Velacord can't write to $home."
   fi
   rm -f "$draft" "$draft.version"
}

running() {
   exact=$(printf %s "$discord" | sed 's/[][*?\\]/\\&/g')
   {
      find /proc/[0-9]*/exe -maxdepth 0 -lname "$exact"
      grep -lxzF "APPIMAGE=$discord" /proc/[0-9]*/environ
   } 2>/dev/null | cut -d / -f 3 | grep -vx "$$" | sort -u
}

make_room() {
   others=$(running) with_velacord=
   for one in $others; do
      ! grep -qs libphoenix "/proc/$one/maps" || with_velacord=1
   done
   if [ -z "$others" ] || [ -n "$with_velacord" ]; then return; fi
   kill $others 2>/dev/null
   tries=10
   while [ $tries -gt 0 ]; do
      left=
      for one in $others; do
         ! kill -0 "$one" 2>/dev/null || left=1
      done
      [ -n "$left" ] || return
      sleep 0.5
      tries=$((tries - 1))
   done
}

move_in_discord() {
   next=$(staged)
   if [ -z "$next" ] || [ -n "$with_velacord" ]; then return; fi
   rm -rf "$ours.old"
   mv "$ours" "$ours.old" || return
   if mv "$next" "$ours"; then
      rm -rf "$ours.old" "$ours.update"
   else
      mv "$ours.old" "$ours"
   fi
}

carry_login() {
   [ ! -e "$home/login-copied" ] && [ "${build%%.*}" -ge 2 ] 2>/dev/null || return
   from=com.discord.libdiscord.storage to=com.discord.libdiscord.storage.integrated failed=
   if [ -z "$(ls -A "${settings%/*}" 2>/dev/null | grep -vx velacord)" ]; then
      : >"$home/login-copied"
      return
   fi
   if command -v secret-tool >/dev/null 2>&1; then
      for name in $(secret-tool search --all --unlock service "$from" 2>&1 >/dev/null | sed -n 's/^attribute\.username = //p'); do
         [ -z "$(secret-tool search service "$to" username "$name" 2>&1 >/dev/null)" ] || continue
         login=$(secret-tool lookup service "$from" username "$name" 2>/dev/null)
         [ -n "$login" ] && printf %s "$login" | secret-tool store --label="$name@$to:default" \
            application rust-keyring service "$to" target default username "$name" || failed=1
      done
      login=
   else
      failed=1
   fi
   [ -z "$failed" ] || tell "Velacord couldn't take your login over to Discord $build. Discord may ask you to log in again."
   : >"$home/login-copied"
}

automatic=1
[ "$(setting auto_update)" != false ] || automatic=
choose_channel
ask_site
[ -z "$automatic" ] || [ -n "$update${VELACORD_SELF_UPDATED:-}" ] || renew_launcher "$@"
unset VELACORD_SELF_UPDATED
follow_discord
know_build
choose_loader
if [ -n "$version" ] && [ -z "$waiting" ]; then
   if [ -n "$update" ] || [ ! -f "$loader" ] || [ "$version" != "$(installed)" ]; then install_loader; fi
   [ -z "$problem" ] || echo "$problem" >&2
fi

if [ -n "$update" ]; then
   [ -z "$problem" ] || exit 1
   [ -n "$version" ] && [ -f "$loader" ] || stop "$site doesn't answer. Check your connection and try again."
   echo "Velacord $(installed) is ready."
   exit
fi
if [ ! -f "$loader" ]; then
   tell "Velacord isn't downloaded yet. Check your connection and open Velacord again."
   exit 1
fi

while [ "${1-}" = --no-runtime ] || [ "${1-}" = --gate-only ]; do
   export VELACORD_GATE_ONLY=1
   shift
done
make_room
move_in_discord
carry_login
export LD_PRELOAD="$loader${LD_PRELOAD:+:$LD_PRELOAD}"
exec ${runner:+"$runner"} "$discord" "$@"
LAUNCHER
}

remember_installer() {
   case $1 in
      */*)
         if [ -f "$1" ]; then
            gzip -c <"$1" | tail -c 8 | od -An -N4 -tu4 | tr -d ' \n' >"$home/installer.crc"
            return
         fi
         ;;
   esac
   rm -f "$home/installer.crc"
}

is_our_shortcut() { [ -L "$shortcut" ] && [ "$(readlink "$shortcut")" = "$home/velacord" ]; }

link_shortcut() {
   if [ ! -e "$shortcut" ] && [ ! -L "$shortcut" ]; then
      mkdir -p "${shortcut%/*}" && ln -s "$home/velacord" "$shortcut" || :
   fi
   if is_our_shortcut; then
      echo "In a terminal: $shortcut"
   else
      echo "In a terminal: $home/velacord"
   fi
}

write_menu() {
   rm -f "$first_entry"
   cat >"$icon" <<'ICON'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" width="512" height="512">
<defs>
<linearGradient id="tile" x1="0" y1="0" x2="100" y2="100" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#1c1936"/><stop offset="1" stop-color="#0d0f1f"/></linearGradient>
<linearGradient id="edge" x1="0" y1="0" x2="100" y2="100" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#8b5cf6" stop-opacity="0.85"/><stop offset="1" stop-color="#3b82f6" stop-opacity="0.35"/></linearGradient>
<linearGradient id="v" x1="29" y1="36" x2="71" y2="76" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#b79cff"/><stop offset="1" stop-color="#6d8dff"/></linearGradient>
<radialGradient id="glow" cx="50" cy="27" r="22" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#f6c453" stop-opacity="0.45"/><stop offset="1" stop-color="#f6c453" stop-opacity="0"/></radialGradient>
</defs>
<rect x="4" y="4" width="92" height="92" rx="22" fill="url(#tile)"/>
<rect x="5" y="5" width="90" height="90" rx="21" fill="none" stroke="url(#edge)" stroke-width="2"/>
<circle cx="50" cy="27" r="22" fill="url(#glow)"/>
<polyline points="29,40 50,78 71,40" fill="none" stroke="url(#v)" stroke-width="13" stroke-linecap="round" stroke-linejoin="round"/>
<path d="M50 13Q50 26 63 26Q50 26 50 39Q50 26 37 26Q50 26 50 13Z" fill="#f6c453"/>
</svg>
ICON
   menu_entry "$entry" Velacord "Discord with Velacord" "$start_options" \
      "StartupWMClass=com.discord.libdiscord" "MimeType=x-scheme-handler/discord;"
   menu_entry "$safe_entry" "Velacord (safe start)" "Discord without plugins, for when Velacord has a problem" " --no-runtime"
   refresh_menu
}

menu_entry() {
   target=$1 name=$2 comment=$3 options=$4
   shift 4
   printf '%s\n' "[Desktop Entry]" "Type=Application" "Name=$name" "Comment=$comment" \
      "Exec=\"$home/velacord\"$options %U" "Icon=velacord" "Terminal=false" \
      "Categories=Network;InstantMessaging;" "$@" >"$target"
}

refresh_menu() {
   if [ -d "${entry%/*}" ] && command -v update-desktop-database >/dev/null; then
      update-desktop-database "${entry%/*}" || :
   fi
}

main "$@"
