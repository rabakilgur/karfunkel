# Karfunkel

A small video player for Windows 11, built on [mpv](https://mpv.io). It plays what mpv plays and needs no setup: the player, ffmpeg and the upscaling shaders are all in the download.

![Karfunkel playing Sprite Fright, with a thumbnail and the chapter's name above the seek bar](docs/screenshot.webp)

**[Try it in your browser](https://rabakilgur.github.io/karfunkel/)**, or [download it](https://github.com/rabakilgur/karfunkel/releases/latest).

<table>
  <tr>
    <td width="50%"><img src="docs/frames.webp" alt="A strip of film frames above the seek bar"><br>Pull up from the seek bar to find a single frame</td>
    <td width="50%"><img src="docs/subtitles.webp" alt="The subtitle menu over a playing film"><br>Everything about subtitles in one menu</td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/start.webp" alt="The start screen with five videos, one of them offering to continue at 5:30"><br>Your last videos go on where you stopped</td>
    <td width="50%"><img src="docs/tv.webp" alt="A film on the TV, and the remote control on a phone"><br>On the TV, with a phone as the remote control</td>
  </tr>
</table>

| TL;DR |
| --- |
| <ul><li>Fast playback with mpv, and a fast, good-looking native Windows UI in [GPUI](https://github.com/zed-industries/gpui)</li><li>File conversion with ffmpeg</li><li>Local AI for subtitles (Whisper), upscaling (Anime4K, FSRCNNX) and frame interpolation (RIFE)</li><li>Casting to Chromecast, DLNA TVs and browsers</li><li>Plenty of other features, listed below</li></ul> |

## Features

- Plays practically every video and audio format
- Controls that get out of the way, with thumbnails and chapter marks on the seek bar
- Precise seeking: pull up while you drag along the seek bar to open a strip of frames, which moves in small steps. Playing, Esc or the X closes it, and the last two go back to where you were
- Your last videos on the start screen, which go on where you stopped
- A playlist to reorder, add to and remove from: Menu > Playlist
- Subtitle, audio and picture settings without editing config files, with speed, picture and tracks remembered for each video
- A button to skip the intro of an episode, found by comparing its sound with other episodes in the folder
- "What did they say?": one key jumps back a few seconds and shows subtitles for just that part
- Subtitle files dropped on the window join the video. A first and a second language for sound and subtitles, and subtitles only when the sound is in another language, if you like
- A page with the file's details: codecs, resolution, HDR type, languages and bitrates
- Subtitles from what is said, made on your computer with [Whisper](https://github.com/openai/whisper), in the spoken language or in English. The first time, Karfunkel downloads 265 MB for it
- Optional upscaling with Anime4K, FSRCNNX, RAVU, KrigBilateral and adaptive sharpening
- Optional smoother motion, with new frames that a neural network (RIFE) computes on a fast graphics card
- Cropping black bars that no scene of the video uses
- A window that keeps the shape of the video, and a pin that can let go while you pause
- A refresh rate of the screen that suits the video, if you want that in fullscreen
- Pausing by itself when headphones disconnect or the computer is locked
- Media keys, and play, pause and next in the preview of the taskbar
- Converting a file to another container, codec or resolution
- Sharing the current file with browsers on your local network, with subtitles, a choice of qualities and a QR code
- Playing on a TV with Chromecast or DLNA, with the window or a phone as the remote control
- In English and German, with a short explanation for every setting

## Download and run

Karfunkel runs on 64-bit Windows 11.

1. Download `karfunkel-<version>-setup.exe` from the [releases](https://github.com/rabakilgur/karfunkel/releases/latest) and run it. It installs for you alone and needs no administrator.
2. Start Karfunkel, then drop a video on the window, with its subtitles if they are in a file of their own. You can also pass files on the command line or use "Open with".

The program is not code-signed, so Windows may warn you about the download.

Settings > About shows when there is a newer version and installs it. Karfunkel asks GitHub for it whenever you open the settings, and at no other time. If you would rather not install anything, unzip `karfunkel-<version>-windows-x64.zip` anywhere and start `karfunkel.exe`. That copy only links to newer versions.

## Keyboard shortcuts

Settings > Shortcuts lists all keys, including those of your own `input.conf`. h is ours, the others are mpv's defaults. To move h to another key, bind that one to `script-message what-did-they-say`.

Tab moves between the buttons, and the Menu key or Shift+F10 opens the menu. On the start screen, Delete removes a video from the list. In the playlist, the arrow keys choose an entry, Enter plays it, Alt+Up and Alt+Down move it, and Delete removes it.

These are the most useful keys:

| Key | Action |
| --- | --- |
| Space, p | Play or pause |
| Left, Right | Seek 5 seconds |
| Down, Up | Seek 1 minute back or forward |
| Shift+Left, Shift+Right | Seek exactly 1 second |
| , . | One frame back or forward |
| Page Down, Page Up | Previous or next chapter |
| < > | Previous or next file |
| 9, 0 | Volume down or up |
| m | Mute |
| [ ] | Play slower or faster |
| Backspace | Normal speed |
| j, J | Next or previous subtitle track |
| # | Next audio track |
| v | Show or hide subtitles |
| z, x | Show subtitles earlier or later |
| h | "What did they say?": back 8 seconds, with subtitles up to where you were |
| l | Set or clear an A-B loop |
| s | Take a screenshot |
| f | Fullscreen |
| Esc | Leave fullscreen |
| Enter | Skip the intro while only that button is shown, otherwise next file |
| Tab | Next button |
| Menu key, Shift+F10 | Open the menu |
| q | Quit |

## Sharing

Sharing is off until you start it. While it is on, other devices on your network can open the address Karfunkel shows and watch the current file in their browser. Files the browser cannot play are converted while they play. Subtitles come along, and a lower quality helps where the Wi-Fi is weak.

Sharing uses plain HTTP and has **no password**. Anyone who can reach your computer on the network can watch the shared file, so only share on networks you trust, and stop sharing when you are done. Windows may ask you to let Karfunkel through the firewall.

### On a TV

"Play on a TV" on the same page of the gear menu lists the Chromecasts and the TVs with DLNA on your network. If a TV is missing, look for a setting such as "Content Sharing" on it, and let Karfunkel through the firewall when Windows asks. The video goes on there, at the same position and with its subtitles, and what the TV cannot play is converted while it plays. TVs by Hisense show no subtitles from other devices, so Karfunkel draws them into the picture there. The TV starts the video again for that once. After that, subtitles come, change and go with a short pause at most, because the TV keeps the converted video: without HDR, and a 4K film in Full HD unless you choose "Source resolution" as the quality. "Back to the original video" starts it again as it was. For HDR films, the page has switches for HDR, HDR10+ and Dolby Vision, in case the TV shows wrong colours; each TV remembers its own. The window stays the remote control: pausing, jumping, the volume, the next file, subtitles, the sound track and the quality all work as always. When you stop it in the window, the video goes on there at once. When you stop it with a phone or at the TV, it is paused in the window at the same position. Karfunkel has to stay open, as it sends the file.

"Phone remote" shows an address and a QR code for a page with the same buttons, "What did they say?" and the HDR switches, for those on the sofa. It exists while the TV plays, and anyone on your network can use it.

TVs only play at the normal speed, and most of them ignore a subtitle delay and how the subtitles look here.

## Configuration

Settings are stored in `%APPDATA%\Karfunkel`. That folder is also mpv's configuration folder, so you can put an `mpv.conf`, an `input.conf` and `scripts` there. See the [mpv manual](https://mpv.io/manual/stable/).

## Building from source

You need:

- [PowerShell 7](https://learn.microsoft.com/powershell/scripting/install/installing-powershell-on-windows)
- [Rust](https://rustup.rs) (the version in `rust-toolchain.toml` is installed automatically)
- Visual Studio 2022 Build Tools with the C++ workload and a Windows 11 SDK

```powershell
git clone https://github.com/rabakilgur/karfunkel
cd karfunkel
.\scripts\fetch-runtime.ps1   # downloads libmpv and ffmpeg
cargo run --release
.\scripts\package.ps1         # builds the zip in dist\, and the setup if Inno Setup 6.7 is installed
```

## Licence and credits

Karfunkel is free software under the [GNU General Public License, version 3 or later](LICENSE). Copyright (c) 2026 Robin Uhl.

It stands on [mpv](https://mpv.io), [FFmpeg](https://ffmpeg.org), [GPUI](https://github.com/zed-industries/gpui), [hls.js](https://github.com/video-dev/hls.js), [rife.cpp](https://github.com/playeriv65/rife.cpp), [RIFE](https://github.com/hzwer/Practical-RIFE), [whisper.cpp](https://github.com/ggml-org/whisper.cpp), [Whisper](https://github.com/openai/whisper) and the authors of the upscaling shaders. The thumbnails follow [thumbfast](https://github.com/po5/thumbfast). Details and source links are in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

The pictures show films by [Blender Studio](https://studio.blender.org/films/): Sprite Fright, Spring, Wing It! and Coffee Run ([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)) and Caminandes 3: Llamigos ([CC BY 3.0](https://creativecommons.org/licenses/by/3.0/)).

The name is an old German word for a glowing red gemstone.
