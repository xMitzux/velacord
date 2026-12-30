#!/bin/sh
# Installs Velacord for Discord Phoenix on macOS.
#
#   curl -fsSL https://assets.velacord.dev/plugins/velacord-macos.sh | sh
#   curl -fsSL https://assets.velacord.dev/plugins/velacord-macos.sh | sh -s -- [options] [Discord's app]
#
#   --channel stable|prerelease   which updates Velacord gets
#   --uninstall                   remove Velacord, keep Discord
#   --launcher-only               rewrite Velacord.app, download nothing
#
# Discord's app only accepts libraries that Discord signed. So Velacord.app
# starts its own copy of it and makes a new one whenever Discord changes.
# Discord's app itself is never changed. The copy may ask you to log in once.
set -eu

main() {
   site=${VELACORD_SITE:-https://assets.velacord.dev}
   channel=${VELACORD_CHANNEL:-}
   home="$HOME/Library/Application Support/Velacord"
   for_all=/Applications/Velacord.app
   for_me=$HOME/Applications/Velacord.app
   registry=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
   refresh=

   while [ $# -gt 0 ]; do
      case $1 in
         --uninstall)
            uninstall
            return
            ;;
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
   choose_app

   discord=${1-}
   if [ -z "$discord" ]; then
      discord=$(choose "$(find_discords)")
      [ -n "$discord" ] || no_discord
   elif ! is_phoenix "$discord"; then
      stop "$discord is not Discord Phoenix. Give the path of its app:" \
         "  $(again) \"/Applications/Discord.app\""
   fi
   discord=$(cd "$discord" && pwd -P)
   echo "Discord Phoenix: $discord"

   if [ -z "$refresh" ]; then
      for other in "$for_all" "$for_me"; do
         [ "$other" = "$app" ] || rm -rf "$other"
      done
   fi
   mkdir -p "$home" "$app/Contents/MacOS" "$app/Contents/Resources"
   write_launcher
   remember_installer "$0"
   write_icon
   write_plist
   /usr/bin/codesign --force --sign - "$app" >/dev/null 2>&1 || :
   "$registry" -f "$app" 2>/dev/null || :

   if [ -n "$refresh" ] && [ -f "$home/libphoenix.dylib" ]; then
      echo "Velacord's launcher is the newest one."
      return
   fi
   echo "Downloading Velacord${channel:+ ($channel)}..."
   if VELACORD_CHANNEL=$channel "$app/Contents/MacOS/velacord" --update; then
      echo "Velacord is installed: $app. Quit Discord, then open Velacord."
   else
      echo "Velacord.app is there, but the download didn't work. It tries again each time you open it." >&2
   fi
   echo "It uses the Discord at $discord. If you move that app, run the installer again."
}

stop() {
   printf '%s\n' "$@" >&2
   exit 1
}

again() { echo "curl -fsSL $site/plugins/velacord-macos.sh | sh -s --"; }

no_discord() {
   stop "There is no Discord Phoenix in your Applications folders. Install it and run this again." \
      "If its app is somewhere else, give the path:" \
      "  $(again) \"/path/to/Discord.app\""
}

uninstall() {
   rm -rf "$home" "$for_all" "$for_me" "$HOME/Library/LaunchAgents/tools.velacord.launcher.plist"
   echo "Velacord is removed. Discord wasn't changed."
}

check_choices() {
   case $channel in
      '' | stable | prerelease) ;;
      *) stop "Velacord has no channel '$channel', only stable and prerelease." ;;
   esac
   [ "$(uname -s)" = Darwin ] || stop "This only works on macOS."
   case $site/ in
      https://*) protocol=https ;;
      http://127.0.0.1[:/]* | http://localhost[:/]*) protocol=http ;;
      *) stop "VELACORD_SITE must start with https:// or be a server on this computer, not $site" ;;
   esac
   case $home in
      *[:\"\'\$\`\\]*) stop "Velacord can't live in $home, because the path has a colon or a quote in it." ;;
   esac
}

choose_app() {
   if [ -n "$refresh" ]; then
      case ${VELACORD_APP:-} in
         '')
            for app in "$for_all" "$for_me"; do
               [ ! -d "$app" ] || return 0
            done
            ;;
         "$for_all" | "$for_me")
            app=$VELACORD_APP
            [ -d "$app" ] || stop "There is no Velacord.app at $app, so nothing was changed."
            return 0
            ;;
         *) stop "VELACORD_APP must be $for_all or $for_me, not $VELACORD_APP" ;;
      esac
   fi
   app=$for_me
   [ ! -w "${for_all%/*}" ] || app=$for_all
}

is_release() {
   case $1 in
      *[!0-9.]* | *.*.*.* | .* | *. | *..*) return 1 ;;
      *.*.*) ;;
      *) return 1 ;;
   esac
}

plist_value() { /usr/bin/plutil -extract "$2" raw "$1/Contents/Info.plist" 2>/dev/null; }

is_phoenix() {
   if [ ! -f "$1/Contents/Info.plist" ] || [ -f "$1/Contents/Helpers/updater_bootstrap" ] ||
      [ -d "$1/Contents/Frameworks/Electron Framework.framework" ]; then
      return 1
   fi
   case $(plist_value "$1" CFBundleIdentifier) in
      com.discord.DesktopGpui | com.hnc.Discord*) ;;
      *) return 1 ;;
   esac
}

find_discords() {
   {
      for folder in /Applications "$HOME/Applications" "$HOME/Applications/Discord Phoenix"; do
         for name in "Discord Phoenix" Discord "Discord PTB" "Discord Canary" "Discord Development"; do
            echo "$folder/$name.app"
         done
      done
      for folder in ${DISCORD_USER_DATA_DIR:+"$DISCORD_USER_DATA_DIR"} "$HOME/Library/Application Support"; do
         for name in discord discordcanary discordptb discorddevelopment; do
            for build in "$folder/$name"/phoenix-*; do
               ! is_release "${build##*/phoenix-}" || printf '%s\n' "$build"/*.app
            done
         done
      done
      /usr/bin/mdfind "kMDItemCFBundleIdentifier == 'com.discord.DesktopGpui' || kMDItemCFBundleIdentifier == 'com.hnc.Discord*'"
   } 2>/dev/null | while IFS= read -r found; do
      if [ "${found#"$home"/}" = "$found" ] && is_phoenix "$found"; then
         (cd "$found" && pwd -P)
      fi
   done | /usr/bin/awk '!known[$0]++'
}

choose() {
   at=1
   if [ "$(printf '%s\n' "$1" | wc -l)" -gt 1 ] && { true <>/dev/tty; } 2>/dev/null; then
      exec 3<>/dev/tty
      pick "$(with_versions "$1")" || exit 1
   fi
   printf '%s\n' "$1" | sed -n "${at}p"
}

with_versions() {
   printf '%s\n' "$1" | while IFS= read -r found; do
      number=$(plist_value "$found" CFBundleShortVersionString) || number=
      echo "${number:+$number  }$found"
   done
}

pick() {
   last=$(printf '%s\n' "$1" | wc -l | tr -d ' ')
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

quoted() { printf "'%s'" "$(printf %s "$1" | sed "s/'/'\\\\''/g")"; }

write_launcher() {
   draft=$app/Contents/MacOS/velacord.$$
   {
      echo '#!/bin/sh'
      echo "home=$(quoted "$home")"
      echo "site=$(quoted "$site")"
      echo "discord=$(quoted "$discord")"
      echo "app=$(quoted "$app")"
      echo "protocol=$protocol"
      echo "registry=$registry"
      launcher
   } >"$draft"
   chmod 755 "$draft"
   mv -f "$draft" "$app/Contents/MacOS/velacord"
}

launcher() {
   cat <<'LAUNCHER'
settings=${LIBDISCORD_DATA_DIR:-$HOME/Library/Application Support/libdiscord}/velacord
loader=$home/libphoenix.dylib
copy=$home/Velacord.app
lock=$home/rebuild.lock
look=6
update= problem=
[ "${1-}" != --update ] || update=1

fail() {
   /usr/bin/osascript -e 'on run argv' -e 'display alert "Velacord" message (item 1 of argv)' -e 'end run' -- "$1" >/dev/null 2>&1
   echo "$1" >&2
   exit 1
}

get() { /usr/bin/curl -fsSL --proto "=$protocol" --proto-redir =https "$@" 2>/dev/null; }

crc_of() { gzip -c <"$1" | tail -c 8 | od -An -N4 -tu4 | tr -d ' \n'; }

facts() {
   /usr/bin/awk '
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

fact() { printf '%s\n' "$list" | /usr/bin/awk -F '\t' -v path="$1" '$1 == path && !found++ { print $2 }'; }

setting() { sed -n "s/^ *$1 *= *//p" "$settings/launcher.conf" 2>/dev/null | tail -n 1 | tr -d ' \r'; }

installed() { cat "$home/version" 2>/dev/null; }

plist_value() { /usr/bin/plutil -extract "$2" raw "$1/Contents/Info.plist" 2>/dev/null; }

is_build() {
   case $1 in
      '' | *[!0-9.]* | .* | *.) return 1 ;;
   esac
}

newer() {
   /usr/bin/awk -v one="$1" -v two="$2" 'BEGIN {
      parts = split(one, a, "."); others = split(two, b, ".")
      if (others > parts) parts = others
      for (i = 1; i <= parts; i++) if (a[i] + 0 != b[i] + 0) exit !(a[i] + 0 > b[i] + 0)
      exit 1
   }'
}

build_of() {
   number=$(plist_value "$1" CFBundleVersion) && short=$(plist_value "$1" CFBundleShortVersionString) || return
   case $number in
      *.*) echo "$number" ;;
      *) echo "$short.$number" ;;
   esac
}

follow_discord() {
   case $discord in
      */phoenix-[0-9]*/*) ;;
      *) return ;;
   esac
   folder=${discord%/phoenix-[0-9]*/*}
   bundle=${discord#"$folder"/phoenix-*/}
   newest=
   for candidate in "$folder"/phoenix-*.*.*; do
      number=${candidate##*/phoenix-}
      case $number in *.*.*.*) continue ;; esac
      is_build "$number" && [ -e "$candidate/$bundle" ] || continue
      if [ -z "$newest" ] || newer "$number" "$newest"; then newest=$number; fi
   done
   [ -z "$newest" ] || discord=$folder/phoenix-$newest/$bundle
}

know_discord() {
   program=$(plist_value "$discord" CFBundleExecutable) || program=Discord
   arch=arm64
   case $(/usr/bin/file -b "$discord/Contents/MacOS/$program" 2>/dev/null) in
      *arm64*) ;;
      *x86_64*) arch=x86_64 ;;
   esac
   [ "$(/usr/sbin/sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ] || arch=x86_64
   file=libphoenix-macos-$arch.dylib

   source=$discord
   build=$(build_of "$discord")
   if [ -d "$copy" ]; then
      updated=$(build_of "$copy")
      if [ -n "$build" ] && [ -n "$updated" ] && newer "$updated" "$build"; then
         source=$copy
         build=$updated
      fi
   fi
   is_build "$build" || build=
}

loader_fits() { /usr/bin/file -b "$loader" 2>/dev/null | grep -q "$arch"; }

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
   [ -z "$automatic$update" ] && loader_fits && [ "$current" = "$channel" ] && return
   list=$(get --max-time 5 "$base/version.json" | facts)
   version=$(fact /loader)
}

renew_launcher() {
   crc=$(fact /launcher_crcs/velacord-macos.sh)
   if [ -z "$crc" ] || [ "$crc" = "$(cat "$home/installer.crc" 2>/dev/null)" ] ||
      [ ! -w "$app/Contents" ] || [ ! -w "$app/Contents/MacOS" ]; then
      return
   fi
   script=$(mktemp "$home/installer.XXXXXX") || return
   if get --max-time 30 -o "$script" "$base/plugins/velacord-macos.sh" &&
      [ "$(crc_of "$script")" = "$crc" ] && [ "$(head -c 9 "$script")" = '#!/bin/sh' ] &&
      VELACORD_SITE=$site VELACORD_APP=$app sh "$script" --launcher-only "$discord" >/dev/null 2>&1; then
      rm -f "$script"
      export VELACORD_SELF_UPDATED=1
      exec "$app/Contents/MacOS/velacord" "$@"
   fi
   rm -f "$script"
}

choose_loader() {
   from=$base/plugins/$file
   crc=$(fact "/loader_crcs/$file")
   if [ -z "$build" ] || [ -z "$version" ]; then return; fi
   release=$(fact "/discord_loaders/$build/release")
   older=$(fact "/discord_loaders/$build/version")
   older_crc=$(fact "/discord_loaders/$build/crcs/macos-$arch")
   case $release$older in *[!A-Za-z0-9.-]*) return ;; esac
   case $release:$older:$older_crc in
      v[0-9]*:?*:[0-9]*)
         from=$site/loaders/$release/$file
         version=$older crc=$older_crc
         ;;
   esac
}

install_loader() {
   draft=$(mktemp "$loader.XXXXXX") || return
   if ! get --max-time 60 -o "$draft" "$from" || [ -z "$crc" ] || [ "$(crc_of "$draft")" != "$crc" ]; then
      problem="The download of Velacord broke off or is damaged. Nothing was changed."
   elif ! mv -f "$draft" "$loader" || ! echo "$version" >"$home/version"; then
      problem="Velacord can't write to $home."
   fi
   rm -f "$draft"
}

is_stale() {
   [ "$stamp" != "$(cat "$home/stamp" 2>/dev/null)" ] ||
      ! /usr/bin/codesign -dv "$copy" 2>&1 | grep -q 'Signature=adhoc'
}

take_lock() {
   tries=20
   while [ $tries -gt 0 ]; do
      if mkdir "$lock" 2>/dev/null; then
         trap 'rm -rf "$lock"' EXIT
         trap 'exit 130' INT TERM
         return 0
      fi
      if [ -n "$(/usr/bin/find "$lock" -maxdepth 0 -mmin +5 2>/dev/null)" ]; then
         rm -rf "$lock"
      else
         sleep 0.5
      fi
      tries=$((tries - 1))
   done
   return 1
}

make_copy() {
   work=$(mktemp -d "$home/Velacord.XXXXXX") || fail "Velacord can't write to $home."
   bundle=$work/Velacord.app
   if ! /bin/cp -cR "$source" "$bundle" 2>/dev/null; then
      rm -rf "$bundle"
      /usr/bin/ditto "$source" "$bundle" || give_up "Velacord couldn't copy Discord Phoenix."
   fi
   /usr/bin/xattr -cr "$bundle"
   name_copy "$bundle/Contents/Info.plist" || give_up "Velacord couldn't set up its copy of Discord Phoenix."
   sign_copy || give_up "Velacord couldn't sign its copy of Discord Phoenix."
   rm -rf "$copy" "$home/Discord.app"
   mv "$bundle" "$copy"
   rmdir "$work"
   echo "$stamp" >"$home/stamp"
   "$registry" -f "$copy" 2>/dev/null
}

sign_copy() {
   identifier=$(plist_value "$bundle" CFBundleIdentifier) || return
   case $identifier in '' | *[!A-Za-z0-9.-]*) return 1 ;; esac
   /usr/bin/codesign --force --sign - -r="designated => identifier \"$identifier\"" "$bundle" >/dev/null 2>&1
}

give_up() {
   rm -rf "$work"
   fail "$1"
}

name_copy() {
   for key in CFBundleName CFBundleDisplayName; do
      /usr/bin/plutil -replace $key -string Velacord "$1" || return
   done
   /usr/bin/plutil -extract LSEnvironment xml1 -o - "$1" >/dev/null 2>&1 ||
      /usr/bin/plutil -insert LSEnvironment -xml '<dict/>' "$1" || return
   /usr/bin/plutil -replace LSEnvironment.DYLD_INSERT_LIBRARIES -string "$loader" "$1" || return
   /usr/bin/plutil -replace LSEnvironment.VELACORD -string "$app" "$1" || return
   if [ -f "$home/logo.icns" ]; then
      cp "$home/logo.icns" "${1%/*}/Resources/Velacord.icns"
      /usr/bin/plutil -remove CFBundleIconName "$1" 2>/dev/null
      /usr/bin/plutil -replace CFBundleIconFile -string Velacord "$1"
   fi
}

running() {
   /bin/ps -axo pid=,comm= | while read -r one path; do
      case $path in
         "$discord/Contents/MacOS/$program" | "$copy/Contents/MacOS/$program") echo "$one" ;;
      esac
   done
}

make_room() {
   others=$(running) with_velacord=
   for one in $others; do
      ! /usr/sbin/lsof -p "$one" 2>/dev/null | grep -q libphoenix || with_velacord=1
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

automatic=1
[ "$(setting auto_update)" != false ] || automatic=
follow_discord
know_discord
choose_channel
ask_site
[ -z "$automatic" ] || [ -n "$update${VELACORD_SELF_UPDATED:-}" ] || renew_launcher "$@"
unset VELACORD_SELF_UPDATED
choose_loader
if [ -n "$version" ]; then
   if [ -n "$update" ] || ! loader_fits || [ "$version" != "$(installed)" ]; then install_loader; fi
   [ -z "$problem" ] || echo "$problem" >&2
fi
if [ -n "$update" ]; then
   [ -n "$version" ] || echo "$site doesn't answer. Check your connection and try again." >&2
   [ -n "$version" ] && [ -z "$problem" ]
   exit
fi

[ -d "$discord" ] || fail "Discord Phoenix is no longer at $discord. Run the Velacord installer again."
stamp="$(/usr/bin/stat -f '%m %z' "$discord/Contents/MacOS/$program") brand $look"
if is_stale && take_lock; then
   ! is_stale || make_copy
   rm -rf "$lock"
   trap - EXIT INT TERM
fi
[ -f "$loader" ] || fail "Velacord isn't downloaded yet. Check your connection and open Velacord again."
make_room
exec /usr/bin/open -a "$copy" --args "$@"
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

write_icon() {
   if [ -z "$refresh" ] || [ ! -f "$home/logo.icns" ]; then
      work=$(mktemp -d)
      if draw_icon "$work"; then
         mv -f "$work/logo.icns" "$home/logo.icns"
         rm -f "$home/Velacord.icns"
      else
         echo "Velacord's icon couldn't be drawn, so the app gets a plain one." >&2
      fi
      rm -rf "$work"
   fi
   [ ! -f "$home/logo.icns" ] || cp "$home/logo.icns" "$app/Contents/Resources/Velacord.icns"
}

draw_icon() {
   logo | /usr/bin/osascript -l JavaScript - "$1/logo.png" >/dev/null 2>&1 && [ -s "$1/logo.png" ] || return
   mkdir "$1/logo.iconset"
   for size in 16 32 128 256 512; do
      for zoom in 1 2; do
         mark=
         [ $zoom = 1 ] || mark=@2x
         /usr/bin/sips -z $((size * zoom)) $((size * zoom)) "$1/logo.png" \
            --out "$1/logo.iconset/icon_${size}x$size$mark.png" >/dev/null 2>&1 || return
      done
   done
   /usr/bin/iconutil -c icns "$1/logo.iconset" -o "$1/logo.icns"
}

logo() {
   cat <<'LOGO'
function run(argv) {
   $(picture(1024)).dataUsingEncoding(5).writeToFileAtomically(argv[0], true);
}

function picture(size) {
   const row = size * 4 + 1;
   const pixels = new Uint8Array(size * row);
   const unit = 100 / size;
   const color = [0, 0, 0, 0];

   const paint = (from, to, along, alpha) => {
      if (alpha <= 0) return;
      const t = Math.min(1, Math.max(0, along));
      const rest = color[3] * (1 - alpha);
      const sum = alpha + rest;
      for (let i = 0; i < 3; i++) color[i] = ((from[i] + (to[i] - from[i]) * t) * alpha + color[i] * rest) / sum;
      color[3] = sum;
   };
   const inside = (distance) => Math.min(1, Math.max(0, 0.5 - distance / unit));
   const tile = (x, y, half, radius) => {
      const right = Math.abs(x - 50) - half + radius;
      const down = Math.abs(y - 50) - half + radius;
      return Math.hypot(Math.max(right, 0), Math.max(down, 0)) + Math.min(Math.max(right, down), 0) - radius;
   };
   const line = (x, y, ax, ay, bx, by) => {
      const dx = bx - ax, dy = by - ay;
      const t = Math.min(1, Math.max(0, ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)));
      return Math.hypot(x - ax - dx * t, y - ay - dy * t);
   };
   const star = (x, y) => {
      if (Math.abs(x - 50) > 13 || Math.abs(y - 26) > 13) return 0;
      let hits = 0;
      for (let i = 0; i < 16; i++) {
         const right = Math.abs(x - 50 + ((i % 4) - 1.5) * unit / 4);
         const down = Math.abs(y - 26 + ((i >> 2) - 1.5) * unit / 4);
         if (Math.sqrt(right) + Math.sqrt(down) <= Math.sqrt(13)) hits++;
      }
      return hits / 16;
   };

   const night = [[28, 25, 54], [13, 15, 31]];
   const edge = [[139, 92, 246], [59, 130, 246]];
   const sail = [[183, 156, 255], [109, 141, 255]];
   const gold = [246, 196, 83];
   for (let down = 0; down < size; down++) {
      for (let right = 0; right < size; right++) {
         const x = (right + 0.5) * unit, y = (down + 0.5) * unit;
         const slope = (x + y) / 200;
         color.fill(0);
         paint(night[0], night[1], slope, inside(tile(x, y, 46, 22)));
         paint(edge[0], edge[1], slope, inside(Math.abs(tile(x, y, 45, 21)) - 1) * (0.85 - 0.5 * slope));
         paint(gold, gold, 0, 0.45 * (1 - Math.hypot(x - 50, y - 27) / 22));
         paint(sail[0], sail[1], ((x - 29) * 42 + (y - 36) * 40) / 3364,
            inside(Math.min(line(x, y, 29, 40, 50, 78), line(x, y, 50, 78, 71, 40)) - 6.5));
         paint(gold, gold, 0, star(x, y));
         const at = down * row + 1 + right * 4;
         for (let i = 0; i < 3; i++) pixels[at + i] = Math.round(color[i]);
         pixels[at + 3] = Math.round(color[3] * 255);
      }
   }
   return png(size, pixels);
}

function png(size, pixels) {
   const text = (bytes) => {
      let all = '';
      for (let at = 0; at < bytes.length; at += 4096) all += String.fromCharCode.apply(null, bytes.subarray(at, at + 4096));
      return all;
   };
   const number = (value) => String.fromCharCode(value >>> 24, value >>> 16 & 255, value >>> 8 & 255, value & 255);
   const table = [];
   for (let n = 0; n < 256; n++) {
      let c = n;
      for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ c >>> 1 : c >>> 1;
      table.push(c);
   }
   const part = (name, data) => {
      const body = name + data;
      let crc = -1;
      for (let i = 0; i < body.length; i++) crc = table[(crc ^ body.charCodeAt(i)) & 255] ^ crc >>> 8;
      return number(data.length) + body + number(~crc);
   };

   let low = 1, high = 0;
   const blocks = ['\x78\x01'];
   for (let at = 0; at < pixels.length; at += 65535) {
      const block = pixels.subarray(at, at + 65535);
      for (const byte of block) { low = (low + byte) % 65521; high = (high + low) % 65521; }
      const length = block.length, last = at + 65535 >= pixels.length ? 1 : 0;
      blocks.push(String.fromCharCode(last, length & 255, length >> 8, ~length & 255, ~length >> 8 & 255), text(block));
   }
   blocks.push(number((high << 16 | low) >>> 0));
   return '\x89PNG\r\n\x1a\n' + part('IHDR', number(size) + number(size) + '\x08\x06\0\0\0') + part('IDAT', blocks.join('')) + part('IEND', '');
}
LOGO
}

write_plist() {
   {
      echo '<?xml version="1.0" encoding="UTF-8"?>'
      echo '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">'
      echo '<plist version="1.0"><dict>'
      plist_text CFBundleIdentifier tools.velacord.launcher
      for key in CFBundleName CFBundleDisplayName CFBundleIconFile; do
         plist_text $key Velacord
      done
      plist_text CFBundleExecutable velacord
      plist_text CFBundlePackageType APPL
      plist_text CFBundleShortVersionString 1.0
      plist_text LSMinimumSystemVersion 13.0
      echo '<key>LSUIElement</key><true/>'
      echo '<key>LSArchitecturePriority</key><array><string>arm64</string><string>x86_64</string></array>'
      echo '</dict></plist>'
   } >"$app/Contents/Info.plist"
}

plist_text() { echo "<key>$1</key><string>$2</string>"; }

main "$@"
