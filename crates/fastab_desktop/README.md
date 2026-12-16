# Fastab Desktop

Native macOS host (`fastab`). The completion popup is an AppKit panel;
the settings window is a SwiftUI app of its own in `macos/`. Completions run in `fastab_engine` on a worker thread.

Follow the [root README](../../README.md) for toolchain and install steps.

## Developing

```bash
cargo run --bin fastab
```

Settings open from the menu bar or a `fastab://` deep link. There is no dashboard
dev server and no `DASHBOARD_URL`.

Headless completions (no overlay):

```bash
cargo run --bin ftab -- engine complete --buffer "git ch"
```

## Layout

- `src/host.rs` — process-wide `NSApplication`, event dispatch
- `src/overlay.rs` — completion requests, insertion, caret placement
- `src/settings_process.rs`, `src/settings_session.rs` — starting and serving the settings app
- `crates/fastab_overlay` — popup layout, theme, AppKit drawing and window
- `crates/fastab_engine` — IR lookup, generators, typed hook IR and native adapters
