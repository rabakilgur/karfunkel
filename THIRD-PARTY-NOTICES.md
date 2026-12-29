# Third-party notices

Karfunkel is licensed under GPL-3.0-or-later, see [LICENSE](LICENSE). It is built on the work listed here.

## libmpv (libmpv-2.dll)

[mpv](https://mpv.io) 0.42.0, GPL build, licensed under GPL-3.0-or-later. The file is taken unmodified from [libmpv-v0.42.0-x86_64-w64-mingw32-gpl.zip](https://github.com/mpv-player/mpv/releases/download/v0.42.0/libmpv-v0.42.0-x86_64-w64-mingw32-gpl.zip) in mpv's own release.

Corresponding source:

- mpv: [tag v0.42.0](https://github.com/mpv-player/mpv/tree/v0.42.0)
- Build scripts: the job `mingw64-full` in [.github/workflows/build.yml](https://github.com/mpv-player/mpv/blob/v0.42.0/.github/workflows/build.yml), which runs [ci/build-mingw64-full.sh](https://github.com/mpv-player/mpv/blob/v0.42.0/ci/build-mingw64-full.sh). The [run that built the release](https://github.com/mpv-player/mpv/actions/runs/41936479105) is public; its `win64, gpl` job produced the zip with the hash that `scripts/fetch-runtime.ps1` checks.
- FFmpeg, linked statically: [commit baa68e6](https://github.com/FFmpeg/FFmpeg/tree/baa68e68b34e2de912eb7e94342cebd2545f05ed), the version the library reports.
- The other statically linked libraries and the toolchain come from the container image `ghcr.io/btbn/ffmpeg-builds/win64-gpl` (digest `sha256:146dd9a98dbd12705cc0c2c56d0bb81f83f2f02f1828c83cc08242e64b810fbd`), built by [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds/tree/c63bb308a1de656b425c132a8102f8fd5389afc5), whose `scripts.d` folder names the source and revision of each library. The image is no longer published and the revision it was built from is not recorded; the link shows the repository on the day of the build, 2026-11-04. The few libraries that mpv's build script fetches itself are listed in that script.

## ffmpeg (ffmpeg.exe)

[FFmpeg](https://ffmpeg.org) 9.1, "essentials" build by [gyan.dev](https://www.gyan.dev/ffmpeg/builds/), licensed under GPL-3.0-or-later. The file is taken unmodified from [ffmpeg-9.1-essentials_build.7z](https://github.com/GyanD/codexffmpeg/releases/tag/9.1).

Corresponding source:

- FFmpeg: [commit 74e4393595](https://github.com/FFmpeg/FFmpeg/commit/74e4393595), as named by the release
- Statically linked libraries: `licenses/ffmpeg-README.txt` in the download is the build's own readme. It ends with the version or commit of most of them, which their projects publish. It gives none for GnuTLS, GMP, libxml2, Fontconfig, libiconv, zlib, bzip2 and liblzma.

## GPUI

[GPUI](https://github.com/zed-industries/gpui) 0.3.0 by Zed Industries, licensed under Apache-2.0. Karfunkel ships a modified copy of its `gpui_renderer_d3d11` crate; the single change is described in [vendor/README.md](https://github.com/rabakilgur/karfunkel/blob/main/vendor/README.md).

## Upscaling shaders

Anime4K, FSRCNNX, RAVU, KrigBilateral and adaptive-sharpen, each under its own licence. Authors, versions and licences are listed in [assets/shaders/README.md](assets/shaders/README.md), which is `shaders/README.md` in the download, next to the licence texts.

## hls.js

The light build of [hls.js](https://github.com/video-dev/hls.js), licensed under Apache-2.0, is part of the web page that sharing serves. Its licence text is in the `licenses` folder of the download.

## thumbfast

The seek bar thumbnails follow the method and options of [thumbfast](https://github.com/po5/thumbfast) by po5 (MPL-2.0). No code from it is included.

## Rust crates

Karfunkel contains the Rust standard library (MIT or Apache-2.0) and the crates in its dependency tree. `scripts/package.ps1` lists them with their licences in `licenses/rust-crates.txt` of the download and puts their licence texts in `licenses/rust/`.
