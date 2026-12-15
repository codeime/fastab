# GPUI vendoring

`vendor/gpui`, `vendor/gpui_platform_apple`, and `vendor/gpui_platform_macos`
contain the standalone `zed-industries/gpui` `v0.3.0` release, licensed under
Apache-2.0 (see `LICENSE-APACHE` in each crate directory).

Provenance:

- Upstream: <https://github.com/zed-industries/gpui>
- Tag / Commit: `v0.3.0` (`531fd5df`)
- Crates patched via root `Cargo.toml` `[patch.crates-io]`:
  - `gpui = "0.3.0"` (`vendor/gpui`, with `image` trimmed to `gif`/`png`/`webp`)
  - `gpui_platform_apple = "0.3.0"` (`vendor/gpui_platform_apple`)
  - `gpui_platform_macos = "0.3.0"` (`vendor/gpui_platform_macos`)

## Fastab patches in `vendor/gpui`

- `src/arena.rs`:
  - `Arena::new` initializes with an empty `chunks` vector (lazy first-chunk
    allocation on first `alloc`), and `App` / `ELEMENT_ARENA` use a 128 KiB
    chunk size (auto-growing by chunk on demand) instead of 1 MiB.
  - `Arena::release_empty_storage` retires all backing chunks when no elements
    are live and `scope_depth == 0`, returning capacity bytes released.
  - `force_clear` is empty-safe; `fastab_resource_fixtures` provides the 3 arena
    retirement tests.
- `src/platform.rs` & `src/text_system.rs`:
  - Adds `PlatformTextSystem::release_idle_caches(&self) -> usize` and
    `TextCacheRelease`.
  - Wraps `TextSystem::wrapper_pool` with a monotonic `generation` so borrowed
    `LineWrapperHandle`s from before an idle release drop their retired
    `CharWidthCache` outside the pool mutex instead of repopulating the pool.
  - `TextSystem::release_idle_caches` retires `font_metrics`, `raster_bounds`,
    `wrapper_pool`, and delegates to `platform_text_system.release_idle_caches()`,
    while keeping font identities intact.
- `src/window.rs`, `src/app.rs`, `src/gpui.rs`:
  - Exposes `App::open_window_sync` for synchronous overlay/settings window
    creation without an extra event-loop turn.
  - Adds `IdleCacheRelease` and `App::release_idle_caches`, retiring cached
    asset references, derived text caches, per-app `element_arena` /
    `event_arena`, fallback thread-local `ELEMENT_ARENA`, `layout_id_buffer`,
    and empty window/entity tracking maps when no windows are open.
  - Removes empty inner maps from `window_invalidators_by_entity` and cleans up
    `tracked_entities` on entity drop and window close.
  - Exports `fastab_resource_fixtures` behind `feature = "test-support"`.

## Fastab patches in `vendor/gpui_platform_apple`

- `src/metal_renderer.rs`:
  - Adds monotonic `generation` tracking and `trim()` to `InstanceBufferPool`
    (with a 256 KiB initial buffer size that doubles on demand, down from 2 MiB);
    `MetalRenderer::drop` trims idle buffers and drops them outside the pool
    mutex so late GPU completions from a closed renderer cannot repopulate the
    pool.
  - Uses double buffering (`setMaximumDrawableCount(2)`) instead of triple
    buffering on `CAMetalLayer`, and `512×512` `DEFAULT_ATLAS_SIZE` in
    `metal_atlas.rs` (down from `1024×1024`, allocating extra textures on
    demand).
  - Production binaries omit `runtime_shaders` so `shaders.metallib` is
    precompiled at build time instead of invoking Apple's runtime Metal shader
    compiler in every window process.
  - Makes `core_video_texture_cache` lazy (`SurfaceTextureCache`) so normal
    autocomplete and Settings frames that draw no video surfaces do not create a
    `CVMetalTextureCache`.
  - Exports the 3 Metal shader/surface-cache fixtures under
    `feature = "test-support"` (keeping `CFGetRetainCount` in
    `gpui_platform_apple.rs` so `cbindgen` never emits host externs into
    `scene.h`).
- `src/open_type.rs`:
  - Upstream `0.3.0` already fixed the CoreFoundation `CFRelease` leaks; Fastab
    extracts `font_attributes` and adds the 3 font-attribute ownership fixtures.
- `src/text_system.rs`:
  - Ports lazy `FontCandidate` registration so built-in static system families
    (`Menlo`, `Helvetica`) materialize only the faces actually selected instead
    of loading every face in the family eagerly, while keeping `has_color_glyphs`
    and PostScript fallback precedence in lockstep.
  - Implements `PlatformTextSystem::release_idle_caches` to retire
    `tab_paragraph_styles` and `sized_fonts` (up to 256 cached `CTFont`s) when
    no windows are open, preserving all `FontId`s.
  - Exports all 8 font/shaping ownership fixtures under
    `feature = "test-support"`.

## Fastab patches in `vendor/gpui_platform_macos`

- `src/platform.rs`:
  - Replaces the append-only `Vec<Box<dyn Action>>` with a monotonic-tag
    `MenuActionRegistry` separating main and Dock menu action sets so repeated
    `set_menus` / `set_dock_menu` calls retire old actions without reusing tags.
  - Exports the 2 menu ownership fixtures under `feature = "test-support"`.
- `src/keyboard.rs`:
  - Wraps `TISCopyCurrentKeyboardLayoutInputSource` in `with_copied_input_source`
    (`CFType::wrap_under_create_rule`) so the `+1` Carbon reference is released
    even on early return or panic, and exports the TIS ownership fixture.
- `src/window.rs`:
  - Upstream `0.3.0` already fixed the `windowDidBecomeKey:` → `resignKeyWindow`
    mutex deadlock. Fastab adds a null check on `actual_range` and `autorelease`
    on the returned `NSAttributedString` in
    `attributed_substring_for_proposed_range`.

## Upstream `0.3.0` fixes that replaced earlier `0.2.2` patches

- Path intermediate textures & 4x MSAA targets were removed upstream in favor of
  `path_tiles_pipeline_state`.
- `MetalAtlas` was rewritten upstream with per-frame deferred tile deallocation.
- `objc2-core-video` / `objc2-metal` natively borrow `&MTLDevice` for
  `CVMetalTextureCache::create`, eliminating the private raw FFI wrapper.
- `windowDidBecomeKey:` releases the window-state lock before `resignKeyWindow`.
- `open_type.rs` CoreFoundation `CFRelease` ownership fixes are upstream.
