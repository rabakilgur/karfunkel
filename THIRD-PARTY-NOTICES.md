# Third-party notices

Karfunkel is licensed under GPL-3.0-or-later, see [LICENSE](LICENSE). It is built on the work listed here.

## libmpv (libmpv-2.dll) and ffmpeg (ffmpeg.exe)

[mpv](https://mpv.io) 0.42.0 and [FFmpeg](https://ffmpeg.org) 9.1, both licensed under GPL-3.0-or-later. libmpv contains FFmpeg too, at [baa68e6](https://github.com/FFmpeg/FFmpeg/commit/baa68e68b34e2de912eb7e94342cebd2545f05ed). Linked into both are the libraries of [FFmpeg-Builds](https://github.com/FFmpeg-Builds/FFmpeg-Builds).

[This project's workflow](https://github.com/rabakilgur/karfunkel/blob/main/.github/workflows/runtime.yml) builds them from unmodified sources, except for the filter below, one [later fix](https://github.com/FFmpeg/FFmpeg/commit/8538c65284488a4d6fb16e1a2f1624269b98e7bc) in FFmpeg and the patches of FFmpeg-Builds. The usual downloads are not used because they contain libdvdcss, which decrypts copy-protected DVDs, and in mpv's case libzvbi, parts of which are under GPL version 2 only and must not be combined with the rest.

The source code of both files and of every library in them is in [third-party-sources.tar](https://github.com/rabakilgur/karfunkel/releases/download/runtime-3/third-party-sources.tar) (1.0 GB). It has lists that name the origin and exact revision of each part, and the scripts and patches used for building. Only the runtime libraries of the compilers are left out: GCC's come under the GCC Runtime Library Exception, Rust's under MIT or Apache-2.0.

The licence texts of all these libraries are in `licenses/library-licenses.txt` of the download, which is [assets/library-licenses.txt](https://github.com/rabakilgur/karfunkel/blob/main/assets/library-licenses.txt) in the repository.

## rife.cpp (rife.dll) and RIFE (rife-4.25.lite-exits.gguf)

New frames for smoother motion come from [rife.cpp](https://github.com/playeriv65/rife.cpp) 0.2.1 by playeriv65, licensed under Apache-2.0, built from unmodified source. Its filter for mpv, licensed under LGPL-2.1-or-later, is in libmpv-2.dll with a few changes: [scripts/mpv-rife.patch](https://github.com/rabakilgur/karfunkel/blob/main/scripts/mpv-rife.patch).

The network is RIFE 4.25 lite from [Practical-RIFE](https://github.com/hzwer/Practical-RIFE) by hzwer, licensed under MIT and trained further by the author of rife.cpp. The licence texts are in `licenses/library-licenses.txt` of the download, below rife.cpp.

## whisper.cpp (speech.exe), Whisper and Silero VAD

Subtitles from speech come from [whisper.cpp](https://github.com/ggml-org/whisper.cpp) 1.9.6 by Georgi Gerganov and others, licensed under MIT, built by the same workflow. `speech.exe` is Karfunkel's own small program around it, [scripts/speech.cpp](https://github.com/rabakilgur/karfunkel/blob/main/scripts/speech.cpp), and contains [Silero VAD](https://github.com/snakers4/silero-vad) 6.2, a network that finds speech, licensed under MIT.

The network that understands speech is [Whisper](https://github.com/openai/whisper) by OpenAI, licensed under MIT. It is not in the download: Karfunkel fetches it from [its own release](https://github.com/rabakilgur/karfunkel/releases/tag/speech-1) when you first create subtitles.

The source code of `speech.exe` is in `third-party-sources.tar` as well, and its licence texts are in `licenses/library-licenses.txt` of the download. That of Whisper is in the release with the network.

## GPUI

[GPUI](https://github.com/zed-industries/gpui) 0.3.0 by Zed Industries, licensed under Apache-2.0. Karfunkel ships a modified copy of its `gpui_renderer_d3d11` crate; the single change is described in [vendor/README.md](https://github.com/rabakilgur/karfunkel/blob/main/vendor/README.md).

## Upscaling shaders

Anime4K, FSRCNNX, RAVU, KrigBilateral and adaptive-sharpen, each under its own licence. Authors, versions and licences are listed in [assets/shaders/README.md](assets/shaders/README.md), which is `shaders/README.md` in the download, next to the licence texts.

## hls.js

The light build of [hls.js 1.7.5](https://github.com/video-dev/hls.js/tree/v1.7.5), licensed under Apache-2.0, is part of the web page that sharing serves. Its licence text is in the `licenses` folder of the download.

## thumbfast

The seek bar thumbnails follow the method and options of [thumbfast](https://github.com/po5/thumbfast) by po5 (MPL-2.0). No code from it is included.

## Rust crates

Karfunkel contains the Rust standard library (MIT or Apache-2.0) and the crates in its dependency tree. `scripts/package.ps1` lists them with their licences in `licenses/rust-crates.txt` of the download and puts their licence texts in `licenses/rust/`.

## Website

The website in `website/` uses the typeface [Archivo](https://github.com/Omnibus-Type/Archivo) (OFL-1.1, [licence text](website/fonts/OFL.txt)) and [Fluent UI System Icons](https://github.com/microsoft/fluentui-system-icons) by Microsoft (MIT, [licence text](website/icons-LICENSE.txt)). Neither is in the download. The films are credited on the page and in the README.
