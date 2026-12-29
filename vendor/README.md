# Vendored crates

## gpui_renderer_d3d11 0.3.0

From crates.io (zed-industries/gpui, commit `531fd5d`, Apache-2.0), with one change in `src/directx_renderer.rs`: `CreateTargetForHwnd(hwnd, false)` is now `true`. GPUI then draws in the window's topmost DirectComposition target, which leaves the non-topmost target free for the video.

Drop this copy and the `[patch.crates-io]` entry once [zed-industries/gpui#407](https://github.com/zed-industries/gpui/pull/407) or [#640](https://github.com/zed-industries/gpui/pull/640) is merged and released.
