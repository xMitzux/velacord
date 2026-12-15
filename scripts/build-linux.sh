#!/bin/sh
set -eu

version=${VELACORD_VERSION:?set VELACORD_VERSION}
out=${1:?usage: build-linux.sh <out dir>}
newest=2.35

case $(uname -m) in
   x86_64) arch=x86_64 ;;
   aarch64) arch=aarch64 ;;
   *) echo "no Linux loader for $(uname -m)" >&2; exit 1 ;;
esac

cargo test --locked --release -p phoenix-hook --lib
cargo build --locked --release -p phoenix-loader

lib=${CARGO_TARGET_DIR:-target}/release/libphoenix.so
grep -aqF "phoenix-version:$version;" "$lib" || { echo "$lib does not carry version $version" >&2; exit 1; }

needs=$(objdump -T "$lib" | grep -o 'GLIBC_2\.[0-9]*' | sed 's/GLIBC_//' | sort -uV | tail -n 1)
echo "needs glibc $needs"
[ "$(printf '%s\n%s\n' "$needs" "$newest" | sort -V | tail -n 1)" = "$newest" ] || {
   echo "the loader needs glibc $needs, Discord itself only $newest" >&2
   exit 1
}

mkdir -p "$out"
cp "$lib" "$out/libphoenix-linux-$arch.so"
LD_PRELOAD="$out/libphoenix-linux-$arch.so" /bin/true
ls -l "$out"
echo LINUX-BUILD-OK
