#!/bin/sh
set -eu

version=${VELACORD_VERSION:?set VELACORD_VERSION}
mingw=$(cygpath -u "${LLVM_MINGW:?set LLVM_MINGW to the unpacked llvm-mingw folder}")
out=${1:?usage: build-windows.sh <out dir>}
target=$(cygpath -u "${CARGO_TARGET_DIR:-target}")
toolchain=stable-x86_64-pc-windows-gnu

export PATH="$mingw/bin:$PATH"

shim=$target/gcc-shim
mkdir -p "$shim" "$out"
cp "$mingw"/lib/clang/*/lib/windows/libclang_rt.builtins-x86_64.a "$shim/libgcc.a"
cp "$mingw/x86_64-w64-mingw32/lib/libunwind.a" "$shim/libgcc_eh.a"
export RUSTFLAGS="-L $(cygpath -am "$shim") ${RUSTFLAGS:-}"

cargo "+$toolchain" test --locked -p phoenix-inject
cargo "+$toolchain" build --locked --release -p phoenix-loader -p phoenix-inject

lib=$target/release/phoenix.dll
grep -aqF "phoenix-version:$version;" "$lib" || { echo "$lib does not carry version $version" >&2; exit 1; }

cp "$lib" "$out/phoenix-windows-x86_64.dll"
cp "$target/release/phoenix-inject.exe" "$out/velacord-windows-x86_64.exe"
ls -l "$out"
echo WINDOWS-BUILD-OK
