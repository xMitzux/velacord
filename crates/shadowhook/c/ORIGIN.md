These files are not ours. They come from ShadowHook by ByteDance, in the version Sunbird adapted to Windows, macOS and desktop Linux:

- ShadowHook: https://github.com/bytedance/android-inline-hook, MIT, see `LICENSE`
- The desktop version: https://github.com/sunbird-tools/sunhook, commit `76bcec8a0327cc9bc8bd3015106879b45590a902`, MIT
- xDL in `third_party/xdl`: MIT, see its `LICENSE`
- linux_syscall_support in `third_party/lss`: BSD, see its `LICENSE`
- `queue.h` and `tree.h` in `third_party/bsd`: BSD, see the top of each file

Only the parts for desktops are here. The Android parts (`arch/arm`, `nothing`, `sh_jni.c`) are left out, no other file was changed.
