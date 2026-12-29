# Design

Karfunkel is a small, fast video player for Windows 11: mpv's power without its config files. This page explains how it is put together and why.

## Video beneath the interface

GPUI has no backdrop blur and cannot see into another window, so mpv does not get a child window. Instead:

1. mpv renders into a composition swap chain (`d3d11-output-mode=composition`) and hands over its address in the `display-swapchain` property.
2. `src/video_layer.rs` shows that swap chain in its own Windows.UI.Composition tree, in the window's non-topmost composition target. Below every panel sits a visual that blurs what is behind it.
3. GPUI draws its content above, in the topmost target. The window is transparent wherever the interface paints nothing.

The Windows compositor does the blurring, so it costs the app nothing and follows moving panels exactly. Without a child window there is nothing that could swallow clicks either.

GPUI 0.3.0 uses the non-topmost target itself, which is why `vendor/gpui_renderer_d3d11` carries a one-line patch. See [vendor/README.md](../vendor/README.md) for when it can go.

## Structure

- `crates/core` has everything without an interface: the libmpv binding (loaded at run time), thumbnails, upscaling presets, converting and sharing.
- `src` is the app. mpv is the single source of truth: one thread waits for its events, `src/player/state.rs` folds observed properties into a state, and the interface sends commands back. The window follows mpv's `fullscreen`, `ontop` and similar properties, so key bindings and scripts work as in mpv.
- With hidden controls nothing is redrawn except the video.

## Thumbnails

thumbfast's method in one process: a second, hidden libmpv instance with cheap decoding options seeks to keyframes and renders small frames in software. It starts with the first hover.

## Sharing

Only the current file is reachable, over plain HTTP and without a password. Files that browsers in general can play are served as they are, with range requests. Everything else gets a complete HLS playlist at once, and ffmpeg produces the requested segments in chunks of about a minute. Seeking therefore works right away, and a viewer who leaves costs no more than the current chunk.

## Converting

ffmpeg writes to a temporary file beside the target and renames it at the end, so a cancelled or failed conversion leaves nothing behind and an existing file is never overwritten. All ffmpeg processes belong to a job object that Windows ends together with the app.

## Updates

Opening the settings asks GitHub for `karfunkel-update.txt` of the latest release: its version, the size and hash of its setup, and a signature. The private key is on the maintainer's computer only, and it only signs a setup that GitHub attests to have built from the maintainer's own commit, so taking over the GitHub account is not enough to send out an update. The app downloads the setup, compares it with the signed hash, closes, and starts the setup, which shows its progress and starts the new version.

For a release, push the tag `v<version>`, wait for the draft, run `scripts/sign-update.ps1 -Version <version>` and publish the draft. Everything else, such as `runtime-<number>`, has to be a prerelease: the app looks for updates in the latest release.

## Settings

`%APPDATA%\Karfunkel\settings.json` holds what was changed in the app. It is applied on top of the user's `mpv.conf` in the same folder, and anything untouched there stays as `mpv.conf` says.
