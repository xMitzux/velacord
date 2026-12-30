#!/bin/sh
# Installs Discord Phoenix for your user, and Velacord with it, on Linux and macOS.
#
#   curl -fsSL https://assets.velacord.dev/plugins/install-discord.sh | sh
#   curl -fsSL https://assets.velacord.dev/plugins/install-discord.sh | sh -s -- [options] [folder]
#
#   --channel stable|prerelease   which updates Velacord gets
#   --no-velacord                 install only Discord
#   --update                      bring this Discord to the build Velacord is tested with
#   --uninstall                   remove this Discord and its Velacord, keep your login
#
# Discord goes to ~/.local/opt/discord-phoenix, on macOS to ~/Applications.
# Running this again replaces it. Unpacking Discord needs brotli or Node.js.
set -eu

main() {
   site=${VELACORD_SITE:-https://assets.velacord.dev}
   channel=${VELACORD_CHANNEL:-}
   velacord=1 update= remove= builds= work=
   trap tidy EXIT
   trap 'exit 130' INT TERM

   while [ $# -gt 0 ]; do
      case $1 in
         --no-velacord) velacord= ;;
         --update) update=1 velacord= ;;
         --uninstall) remove=1 ;;
         --channel=*) channel=${1#*=} ;;
         --channel)
            channel=${2-}
            [ $# -lt 2 ] || shift
            ;;
         -*) stop "There is no option $1. These work: --channel stable|prerelease, --no-velacord, --update, --uninstall" ;;
         *) break ;;
      esac
      shift
   done
   [ -z "$update" ] || [ -z "$remove" ] || stop "--update and --uninstall don't go together."
   know_system
   check_choices
   folder=$(real "${1:-$folder}")
   read_marker
   if [ -n "$remove" ]; then
      uninstall
      return
   fi

   find_tested
   if [ -n "$update" ]; then
      [ -n "$builds" ] || no_tested
      if [ -n "$installed" ] && ! newer "$version" "$installed"; then
         if [ "$version" = "$installed" ]; then
            echo "You already have the newest Discord, $installed."
            move_launchers
         else
            echo "Discord $installed stays. It is newer than $version, the build Velacord is tested with."
         fi
         return
      fi
   fi
   find_unpacker
   chosen=1
   if [ -z "$update" ] && { true <>/dev/tty; } 2>/dev/null; then
      find_latest
      [ -n "$builds" ] || stop "Discord has no Phoenix for $system on $machine."
      exec 3<>/dev/tty
      pick || exit 1
   fi
   [ -n "$builds" ] || no_tested

   IFS='|' read -r version url hash size label <<END
$(printf '%s' "$builds" | sed -n "${chosen}p")
END
   download
   put_in_place
   echo "Discord $version is installed: $program"
   if [ -n "$velacord" ]; then
      echo "Installing Velacord..."
      app=
      velacord_installer "$program"
   else
      move_launchers
   fi
}

stop() {
   printf '%s\n' "$@" >&2
   exit 1
}

no_tested() { stop "The Discord build for Velacord couldn't be loaded from $base/discord.json. Check your connection and try again."; }

tidy() {
   if [ -n "$work" ]; then
      if [ -e "$work/old" ] && [ ! -e "$place" ] && ! mv "$work/old" "$place"; then
         echo "Your previous Discord is in $work/old." >&2
         return
      fi
      rm -rf "${work:?}"
   fi
}

know_system() {
   machine=$(uname -m)
   case $(uname -s) in
      Linux)
         system=linux platform=linux
         folder=$HOME/.local/opt/discord-phoenix
         home=${XDG_DATA_HOME:-$HOME/.local/share}
         settings=${LIBDISCORD_DATA_DIR:-$home/discord-phoenix}/velacord
         ;;
      Darwin)
         system=macos platform=osx
         folder=$HOME/Applications
         home="$HOME/Library/Application Support"
         settings=${LIBDISCORD_DATA_DIR:-$home/libdiscord}/velacord
         [ "$(/usr/sbin/sysctl -n hw.optional.arm64 2>/dev/null)" != 1 ] || machine=arm64
         ;;
      *) stop "This only works on Linux and macOS." ;;
   esac
   case $machine in
      x86_64 | amd64) machine=x86_64 arch=x64 ;;
      arm64 | aarch64) machine=aarch64 arch=arm64 ;;
      *) stop "Discord has no Phoenix for $system on $machine." ;;
   esac
}

check_choices() {
   case $channel in
      '') channel=$(setting channel) ;;
      stable | prerelease) ;;
      *) stop "Velacord has no channel '$channel', only stable and prerelease." ;;
   esac
   case $site/ in
      https://*) protocol=https ;;
      http://127.0.0.1[:/]* | http://localhost[:/]*) protocol=http ;;
      *) stop "VELACORD_SITE must start with https:// or be a server on this computer, not $site" ;;
   esac
   base=$site/prerelease
   if [ "$channel" != prerelease ]; then channel=stable base=$site; fi
}

setting() { sed -n "s/^ *$1 *= *//p" "$settings/launcher.conf" 2>/dev/null | tail -n 1 | tr -d ' \r'; }

real() {
   above=$(dirname -- "$1")
   if [ -d "$1" ]; then
      (cd "$1" && pwd -P)
   elif [ -d "$above" ]; then
      echo "$(cd "$above" && pwd -P)/$(basename -- "$1")"
   else
      echo "$1"
   fi
}

read_marker() {
   installed=$(sed -n 1p "$folder/.install-discord" 2>/dev/null) || installed=
   bundle=
   if [ "$system" = macos ]; then
      bundle=$(sed -n 2p "$folder/.install-discord" 2>/dev/null) || bundle=
      case $bundle in
         */*) bundle= ;;
         *.app) ;;
         *) bundle= ;;
      esac
   elif [ -z "$installed" ] && [ -n "$(ls -A "$folder" 2>/dev/null)" ]; then
      stop "$folder has files that didn't come from this installer, so nothing was changed."
   fi
}

uninstall() {
   if [ -z "$installed" ]; then
      echo "There is no Discord from this installer in $folder."
   else
      if [ "$system" = macos ]; then
         [ -z "$bundle" ] || rm -rf "${folder:?}/${bundle:?}"
         rm -f "${folder:?}/.install-discord"
      else
         rm -rf "${folder:?}"
         clear_staged
      fi
      echo "Discord $installed is removed from $folder. Your login stays."
   fi
   if [ "$system" = linux ] && starts_from_here "$home/velacord/velacord"; then
      app=
      velacord_installer --uninstall
   elif [ "$system" = macos ] || [ -f "$home/velacord/velacord" ]; then
      echo "Velacord stays. This removes it too:"
      echo "  curl -fsSL $site/plugins/velacord-$system.sh | sh -s -- --uninstall"
   fi
}

clear_staged() {
   for rest in update old; do
      if [ -n "$(find "$folder.$rest" -maxdepth 2 -name .install-discord 2>/dev/null | head -n 1)" ]; then
         rm -rf "${folder:?}.${rest:?}"
      fi
   done
}

get() { curl -fsSL --proto "=$protocol" --proto-redir =https "$@" 2>/dev/null; }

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

fact() { printf '%s\n' "$list" | awk -F '\t' -v path="$1" '$1 == path && !found++ { print $2 }'; }

find_tested() {
   list=$(get "$base/discord.json" | facts)
   entry=/distros/$system-$machine
   version=$(fact "$entry/version")
   offer "$(fact "$entry/url")" "$(fact "$entry/sha256")" "$(fact "$entry/size")" "(recommended, tested with Velacord)"
}

find_latest() {
   for release in stable ptb canary development; do
      list=$(curl -fsS --proto =https "https://discord.com/api/updates/distributions/phoenix/manifests/latest?channel=$release&platform=$platform&arch=$arch" 2>/dev/null | facts)
      version=$(printf '%s\n' "$list" | awk -F '\t' '$1 == "/full/host_version" { printf "%s%s", dot, $2; dot = "." }')
      offer "$(fact /full/url)" "$(fact /full/package_sha256)" '' "(newest on $release)"
   done
}

offer() {
   if is_release "$version" && is_from_discord "$1" && [ -n "$2" ]; then
      builds="$builds$version|$1|$2|$3|$4
"
   fi
}

is_release() {
   case $1 in
      *[!0-9.]* | *.*.*.* | .* | *. | *..*) return 1 ;;
      *.*.*) ;;
      *) return 1 ;;
   esac
}

is_from_discord() {
   host=${1#https://}
   host=${host%%.*}
   case $host in '' | *[!a-z0-9-]*) return 1 ;; esac
   case $1 in
      *[!A-Za-z0-9:/._-]*) return 1 ;;
      "https://$host.dl2.discordapp.net/distro/phoenix/"*) ;;
      *) return 1 ;;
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

find_unpacker() {
   if command -v brotli >/dev/null; then
      unpack() { brotli -dc; }
   elif command -v node >/dev/null; then
      unpack() {
         node -e 'require("stream").pipeline(process.stdin, require("zlib").createBrotliDecompress(), process.stdout, (error) => process.exit(error ? 1 : 0))'
      }
   else
      stop "Discord's package needs brotli to unpack. Install it, then run this again:" \
         "  Debian, Ubuntu: sudo apt install brotli" \
         "  Fedora: sudo dnf install brotli" \
         "  Arch: sudo pacman -S brotli" \
         "  macOS: brew install brotli"
   fi
}

pick() {
   last=$(printf '%s' "$builds" | wc -l | tr -d ' ')
   at=1
   {
      [ -z "$installed" ] || echo "Discord $installed is installed in $folder."
      echo "Which Discord Phoenix do you want? (arrow keys and Space, Enter to install, Esc to cancel)"
   } >&3
   before=$(stty -g <&3)
   trap 'close_keys; tidy' EXIT
   stty -icanon -echo min 1 time 0 <&3
   printf '\033[?25l' >&3
   answer=
   while [ -z "$answer" ]; do
      draw >&3
      case $(read_key) in
         up) [ "$at" -eq 1 ] || at=$((at - 1)) ;;
         down) [ "$at" -gt "$last" ] || at=$((at + 1)) ;;
         space)
            if [ "$at" -le "$last" ]; then
               chosen=$at
            elif [ -n "$velacord" ]; then
               velacord=
            else
               velacord=1
            fi
            ;;
         enter) answer=0 ;;
         leave) answer=1 ;;
      esac
      [ -n "$answer" ] || printf '\033[%dA' $((last + 2)) >&3
   done
   close_keys
   trap tidy EXIT
   return $answer
}

draw() {
   row=0
   printf '%s' "$builds" | while IFS='|' read -r version url hash size label; do
      row=$((row + 1)) mark=' '
      [ $row -ne "$chosen" ] || mark='*'
      [ "$version" != "$installed" ] || label="$label, installed"
      draw_line $row "($mark) $version $label"
   done
   mark=' '
   [ -z "$velacord" ] || mark=x
   printf '\033[K\n'
   draw_line $((last + 1)) "[$mark] Install Velacord too"
}

draw_line() {
   if [ "$1" -eq "$at" ]; then
      printf '\033[1;36m> %s\033[0m\033[K\n' "$2"
   else
      printf '  %s\033[K\n' "$2"
   fi
}

read_byte() { dd bs=1 count=1 <&3 2>/dev/null | od -An -tx1 | tr -d ' \n'; }

read_key() {
   case $(read_byte) in
      0a | 0d) echo enter ;;
      20) echo space ;;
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

sum_of() {
   if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d ' ' -f 1
}

download() {
   near=$folder
   [ "$system" = macos ] || near=$(dirname -- "$folder")
   mkdir -p "$near"
   place=$folder
   work=$(mktemp -d "$near/.install-discord.XXXXXX")
   echo "Getting Discord $version..."
   curl -fL --proto =https --proto-redir =https --progress-bar -o "$work/package" "$url" ||
      stop "The download of Discord broke off. Nothing was changed."
   if [ -n "$size" ] && [ "$(wc -c <"$work/package" | tr -d ' ')" != "$size" ]; then
      stop "The download of Discord has the wrong size. Nothing was changed."
   fi
   [ "$(sum_of "$work/package")" = "$hash" ] || stop "The download of Discord is damaged (SHA-256 differs). Nothing was changed."

   echo "Unpacking..."
   mkdir "$work/new"
   { unpack <"$work/package" && touch "$work/whole"; } |
      { tar -x -f - -C "$work/new" --strip-components=1 files && cat >/dev/null; } &&
      [ -e "$work/whole" ] || stop "Discord's package couldn't be unpacked. Nothing was changed."
   rm -f "${work:?}/package"
}

put_in_place() {
   if [ "$system" = macos ]; then
      name=$(cd "$work/new" && ls -d -- *.app 2>/dev/null | head -n 1)
      [ -n "$name" ] || stop "Discord's package has no app in it. Nothing was changed."
      program=$folder/$name
      if [ -e "$program" ] && [ "$name" != "$bundle" ]; then
         stop "$program is there already and didn't come from this installer, so nothing was changed."
      fi
      swap "$work/new/$name" "$program"
      [ -z "$bundle" ] || [ "$bundle" = "$name" ] || rm -rf "${folder:?}/${bundle:?}"
      bundle=$name
      printf '%s\n%s\n' "$version" "$name" >"$folder/.install-discord"
      return
   fi
   for name in bin/discord-phoenix bin/DiscordDevelopment ''; do
      [ ! -f "$work/new/$name" ] || [ ! -x "$work/new/$name" ] || break
   done
   [ -n "$name" ] || stop "Discord's package has no program in it that can start. Nothing was changed."
   program=$folder/$name
   echo "$version" >"$work/new/.install-discord"
   swap "$work/new" "$folder"
   clear_staged
}

swap() {
   place=$2
   [ ! -e "$place" ] || mv "$place" "$work/old"
   mv "$1" "$place"
   rm -rf "${work:?}/old"
}

aim_of() { sed -n "s/^discord='\(.*\)'$/\1/p" "$1" 2>/dev/null | head -n 1 | sed "s/'\\\\''/'/g"; }

starts_from_here() {
   aim=$(aim_of "$1")
   case $aim in
      "$folder"/*) ;;
      *) return 1 ;;
   esac
}

move_launchers() {
   if [ "$system" = linux ]; then
      program=$folder/bin/discord-phoenix
      [ -x "$program" ] || program=$folder/bin/DiscordDevelopment
      ! starts_from_here "$home/velacord/velacord" || [ "$aim" = "$program" ] || move_launcher ''
      return
   fi
   program=$folder/$bundle
   [ -n "$bundle" ] || return 0
   for app in /Applications/Velacord.app "$HOME/Applications/Velacord.app"; do
      ! starts_from_here "$app/Contents/MacOS/velacord" || [ -d "$aim" ] || move_launcher "$app"
   done
}

move_launcher() {
   app=$1
   if [ "$(setting auto_update)" = false ]; then
      echo "Velacord still starts $aim, because its updates are turned off. Install Velacord again to change that."
   elif (velacord_installer --launcher-only "$program") >/dev/null; then
      echo "Velacord now starts $program."
   else
      echo "Velacord still starts $aim. Install Velacord again to change that." >&2
   fi
}

velacord_installer() {
   script=$(mktemp)
   if ! get -o "$script" "$base/plugins/velacord-$system.sh" || ! is_ours "$1"; then
      rm -f "$script"
      stop "Velacord's installer couldn't be loaded from $base. Check your connection and try again."
   fi
   status=0
   VELACORD_CHANNEL=$channel VELACORD_APP=$app sh "$script" "$@" </dev/null || status=$?
   rm -f "$script"
   return $status
}

is_ours() {
   [ "$1" = --launcher-only ] || return 0
   list=$(get "$base/version.json" | facts)
   [ "$(fact "/launcher_crcs/velacord-$system.sh")" = "$(gzip -c <"$script" | tail -c 8 | od -An -N4 -tu4 | tr -d ' \n')" ]
}

main "$@"
