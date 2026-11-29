# Third-party code

`src/input.rs` is adapted from `gpui` 0.2.2's `examples/input.rs`, distributed under the Apache License 2.0 by the GPUI/Zed contributors. https://github.com/zed-industries/zed

`vendor/xattr` is xattr 0.2.3, with one platform-constant compatibility fix. Its original Apache-2.0 and MIT license files are included in that directory.

The default panel proportions, menu organization, and debugger chrome follow RAD Debugger's `src/raddbg/raddbg_core.c` (Epic Games Tools). The implementation is in GPUI; the upstream MIT notice is retained in `licenses/RADDEBUGGER-LICENSE`.

The native backend's separation of OS process control, code navigation, and UI was guided by RAD Debugger's `src/linux/demon/linux_demon.c` and `src/dbg_engine/dbg_engine_ctrl.c` in the user's checkout. The Linux backend here is an independent Rust implementation. iced-x86 supplies the in-process x86 decoder/formatter under its MIT license.
