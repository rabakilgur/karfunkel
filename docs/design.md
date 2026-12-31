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

- `crates/core` has everything without an interface: the libmpv binding (loaded at run time), thumbnails, upscaling presets, converting, sharing and casting.
- `src` is the app. mpv is the single source of truth: one thread waits for its events, `src/player/state.rs` folds observed properties into a state, and the interface sends commands back. The window follows mpv's `fullscreen`, `ontop` and similar properties, so key bindings and scripts work as in mpv.
- With hidden controls nothing is redrawn except the video.

## Language

The English text in the code is the key of its translation: `tr("Off")` marks it, also in constants, and it becomes German when it is shown. All German texts are in one table, `src/language/german.rs`. A test reads the sources and fails for a text without an entry, an entry nobody uses, and a text that is not marked. `crates/core` stays English, as do mpv and RIFE; `language::message` translates what they say with the patterns in `src/language/messages.rs`, and whatever fits none of them stays as it is.

The shortcuts page reads the bindings mpv really uses, leaves out keys the window never sends, and names their commands with the table in `src/menus/settings/shortcuts.rs`. A new key needs a line there; without one, it appears under "Other commands".

## Subtitles

`Link::open` in `src/player.rs` tells subtitles from videos by the extensions mpv itself looks for. Those that come with a video are added once mpv has loaded it, those that come alone join the video that is open.

"What did they say?" selects a track for a few seconds, and mpv's thread takes it back when the position leaves the passage. mpv would keep the track as the user's choice for the next files and for the next time this file is opened, so it is also taken back when the file ends and before the app quits.

## Smooth motion

"Blend" is mpv's own interpolation, which mixes neighbouring frames. The RIFE choices compute new frames with a neural network: `rife.dll`, built from [rife.cpp](https://github.com/playeriv65/rife.cpp), runs it on the graphics card through Vulkan, and its filter for mpv is built into our `libmpv-2.dll`. `crates/core/src/interpolation.rs` adds that filter to the running video.

- The filter makes as many frames as divide the screen's rate evenly, about 60 per second, and mpv follows the screen, so that every frame stays equally long.
- When the graphics card is too slow for the chosen level, the filter takes a faster one by itself.
- It never falls back to the processor or to Vulkan on top of Direct3D 12. If no graphics card can do it, the video plays on as it is and the choice goes back to "Off".
- The frames take a detour through the computer's memory, so the filter is only there while it is chosen.

`scripts/mpv-rife.patch` holds our changes to the filter. `rife.dll`, the filter and the header they share have to come from the same revision.

## Black bars

`crates/core/src/bars.rs` has ffmpeg decode at least 24 frames, or one for about every 20 seconds of the video, spread over all of it, and only cuts what is black in every one of them. Long videos are read at their keyframes, which is much faster. The crop therefore comes once, some seconds after the start, instead of following each scene. mpv applies it while drawing (`video-crop`), so hardware decoding and HDR stay as they are. mpv's output misses such a change now and then until the next one comes, so the app repeats it until mpv reports the new size. It is set for the current file only, and is no choice of the user's that would have to be remembered.

## Window and screen

- Each part that Windows has a say in has a file of its own in `src/window`. `messages.rs` listens to the window's messages. As those can arrive while GPUI is busy, it only passes them on through a channel.
- The refresh rate is changed as a temporary mode (`CDS_FULLSCREEN`), which Windows takes back when the app ends, even after a crash. A change takes seconds, so it runs on a thread of its own. Development builds only test whether Windows would take the mode.
- Windows names refresh rates by whole numbers: 59 stands for 59.94 Hz. `rate::exact` turns them back, for mpv as well.
- The pin is mpv's `ontop` and stays what the user has chosen, also while the window lets go in a pause.
- A window that is locked to the shape of the video still differs from it by a part of a pixel, and mpv rounds the picture down, which left a black line at one edge. While the shapes match, `ratio.rs` therefore switches mpv's `keepaspect` off, so that the picture is drawn into the whole window. "Zoom to fill" shows as on then, but `panscan`, which stands for the user's choice and is remembered, stays as it is.
- The media keys reach mpv through Windows' media controls. libmpv leaves those out unless `media-controls` is set.

## Thumbnails

thumbfast's method in one process: a second, hidden libmpv instance with cheap decoding options seeks to keyframes and renders small frames in software. It starts with the first hover.

## Intros

`crates/core/src/intros.rs` looks for the part of an episode's sound that its neighbours in the folder have as well. ffmpeg decodes the first quarter, at most ten minutes, and every 32 ms become a 32-bit number after Haitsma and Kalker's audio fingerprint, which hardly changes with the encoder or the loudness. Rather than skip a scene, it finds nothing:

- Only videos are searched, as songs often start the same.
- The names have to be the same up to a number. Seasons, parts, discs and years are no episodes, nor are files of film length unless their name says so.
- The common part takes between 15 seconds and 2 minutes, and has to end within what was searched. Silence and steady sounds do not count. Skipping ends a second early.
- With more than one neighbour, two of up to three have to have the same part.

An episode of 24 minutes takes about half a second. The numbers are kept in `%LOCALAPPDATA%\Karfunkel\intros` for the last 500 files, so that going through a season reads each file once. mpv's thread tells the interface when the intro starts and ends, as nothing else follows the position while the controls are hidden.

## Recent videos

`src/recent.rs` keeps the list in `%LOCALAPPDATA%\Karfunkel\recent`. mpv's thread adds a video when it closes. Every window is a program of its own, so each change locks the file and reads it anew.

- The start screen reads the list at once, so that it has its final shape from the first frame. Whether the files are still there, one thread per drive finds out, as a sleeping or missing network drive may take minutes to answer.
- The pictures are made by ffmpeg when the start screen shows, not when a video closes: that way closing stays instant and a shutdown loses nothing. The name of a picture contains the position, so an outdated one is never shown. A picture fills its card if that hides no more than a third of it, as with 21:9 and 4:3. Others, such as videos from a phone, keep their bars.
- Continuing sets mpv's `start` in its `on_load` hook. As an option of `loadfile` it would get lost when mpv puts the rest of the folder into the playlist.

## Sharing

Only the current file is reachable, over plain HTTP and without a password. Files that browsers in general can play are served as they are, with range requests. Everything else gets a complete HLS playlist at once, and ffmpeg produces the requested segments in chunks of about a minute. Seeking therefore works right away, and a viewer who leaves costs no more than the current chunk.

Every quality is a stream of its own with the same segments, and all streams share the limits on processes and disk space. They have names instead of numbers of lines, because a film without its black bars has fewer lines than its category says; the size next to the name is the real one. "Source resolution" is the file itself where browsers can play it, and otherwise a conversion in the same size, up to 4096 × 2304. As few computers convert 4K HDR fast enough, a conversion starts in Full HD until somebody chooses more. Not every TV plays H.264 in 4K: Chromecasts before the one with Google TV don't. A TV therefore gets a conversion in Full HD unless "Source resolution" is chosen, and then again if it refuses the large one.

Text subtitles become WebVTT. One ffmpeg process converts all tracks of a file at once and the viewer gets the text as it grows, because finding subtitles in a large file means reading all of it. Picture subtitles are burnt in, and so is text for TVs that show no subtitles themselves: ffmpeg copies the track to an ASS file once, which libass then draws. Each process reads ten seconds more before its first segment, so that a subtitle does not vanish where two chunks meet.

The address of everything below the page contains a random number. Other websites may read what is there, which the players of TVs need, but not the page that says the number.

## Casting

`crates/core/src/cast.rs` hides Chromecasts and DLNA devices behind one interface. Both fetch the file from the sharing server, which runs for them alone unless the user shares the file as well: then it has no page, and only the TV is told the address. A connection has a thread that tries the versions of a file one after the other, the untouched one first if the device says it can play it.

- **Chromecast**: mDNS finds it, and a TLS connection carries protobuf messages with JSON in them to the default media receiver, Google's own player. Its certificate is not checked, as every device makes its own. The converted version is the same HLS as for browsers, with WebVTT subtitles that can change without loading the video anew.
- **DLNA**: SSDP finds it, and SOAP requests control it. Some TVs never answer the search and only announce themselves, as seen with one by Hisense, so Karfunkel listens for that as well. Devices that take no video over HTTP are speakers, which are not offered for a video. HLS is rare there, so the converted version is one endless MPEG-TS stream. It has no length and cannot be searched, so every jump loads it again from the new position. Subtitles are offered as SRT in the ways that Samsung, LG and Sony look for them.
  - TVs always play the first sound track, and DLNA cannot tell them to take another. For a Matroska file, the server therefore sends a list of tracks in which the chosen one comes first (`share/tracks.rs`). The list keeps its size, so everything else in the file stays where it is and jumps work. Other files are converted for that.
  - Hisense's VIDAA says that it plays no HLS but does, so it gets the converted version that way and can jump in it. It never asks for subtitles, nor does it show those in the file, so they are burnt in. That means a conversion to SDR, in Full HD unless "Source resolution" is chosen. One TV showed a film with HDR10, HDR10+ and Dolby Vision in grey, and with HDR10 alone as it should be, so these two are switched off for these TVs at first. The server hides what is switched off: one byte of each entry changes on the way, which takes no conversion. The choice is remembered by the name of the TV. While it loads, it already says that it plays, at the position where the last file was, so only a position that moves counts.
  - Loading something new takes that TV about five seconds, a jump about one, and after a jump it asks for the playlist and the segments again. That was measured for jumps out of its buffer of about 20 seconds, and still has to be for those within it. So its address (`…+chosen`) never says which subtitles are in the picture. All variants are cut at the same times, and the server sends whichever is chosen at the moment. For another choice, Karfunkel has the server convert the segment at the current position first and then lets the TV jump to where it is. Without subtitles, the TV stays with that stream, and only the user goes back to the original file, as that means loading. For "What did they say?" the server also knows when the passage ends, so the subtitles stop there without another jump.

While a TV plays, mpv goes on without sound (`ao=null`) and picture (`vid=no`) as its clock. Everything in the window therefore keeps working, from key bindings to the playlist, chapters and the position to resume at. `Follower` compares mpv and the TV four times a second: what has changed here goes to the TV, and what has changed there comes back. While the TV loads, mpv has to wait. It pauses for that, which `State::hold` keeps from looking like the user's own pause. What a TV changes in mpv, such as the volume, is put back afterwards and never gets into the settings or into what is remembered for a video.

The phone remote is a page of the same server. It asks for the state once a second, its commands need a header that no other website can send, and no website can show it in a frame. Its stop button pauses the video here, as whoever holds the phone may be in another room.

With `KARFUNKEL_SHARE_LOCAL`, a debug build looks for TVs only on this computer and refuses to connect to anything else. `cargo run -p karfunkel-core --example tv` provides two of them that print what they are told.

## Converting

ffmpeg writes to a temporary file beside the target and renames it at the end, so a cancelled or failed conversion leaves nothing behind and an existing file is never overwritten. All ffmpeg processes belong to a job object that Windows ends together with the app.

## Subtitles from speech

ffmpeg decodes the sound, and `speech.exe` turns it into text with [whisper.cpp](https://github.com/ggml-org/whisper.cpp), on the graphics card through Vulkan or on the processor. Everything happens on this computer. `crates/core/src/speech.rs` runs both and keeps the result.

- It is a program of its own because whisper.cpp ends its process when a graphics driver fails. The player then goes on, and so do the subtitles, on the processor.
- ffmpeg has a filter for whisper.cpp, but it cuts the sound at fixed lengths or computes a full step for each short sentence, and carries on after errors without a word.
- `scripts/speech.cpp` looks for speech first, with a second, tiny network. Each step then begins with speech and ends in a pause, silence and music cost nothing, and text that Whisper makes up where nobody speaks is left out.
- The work begins where the player is and goes back to the beginning later. What is done is kept with its times in `%LOCALAPPDATA%\Karfunkel\subtitles`, so it can stop and go on at any time.
- The network is a download of its own from a release `speech-<number>`, which `.github/workflows/speech-model.yml` publishes. Its hash is in the code.
- It is Whisper's `small` in eight bits. On a processor with four cores it is about four times as fast as people speak, also when it translates. `medium` makes only a few mistakes less there, but can barely keep up, and `turbo` cannot translate.

## Updates

Opening the settings asks GitHub for `karfunkel-update.txt` of the latest release: its version, the size and hash of its setup, and a signature. The private key is on the maintainer's computer only, and it only signs a setup that GitHub attests to have built from the maintainer's own commit, so taking over the GitHub account is not enough to send out an update. The app downloads the setup, compares it with the signed hash, closes, and starts the setup, which shows its progress and starts the new version.

For a release, push the tag `v<version>`, wait for the draft, run `scripts/sign-update.ps1 -Version <version>` and publish the draft. Everything else, such as `runtime-<number>` and `speech-<number>`, has to be a prerelease: the app looks for updates in the latest release.

## Settings

`%APPDATA%\Karfunkel\settings.json` holds what was changed in the app. It is applied on top of the user's `mpv.conf` in the same folder, and anything untouched there stays as `mpv.conf` says.

With "Remember settings for each video", which is on by default, `src/remembered.rs` keeps speed, picture, tracks and delays in a file per video in `%LOCALAPPDATA%\Karfunkel\videos`. mpv's own resume files can't do this: they are only written when mpv quits, and leave out what equals `mpv.conf` even if the general value is another one.

- mpv waits at four of its hooks: before a video opens, its values are set, and its tracks once more when mpv knows them, as it forgets numbers chosen for a video with other tracks. When it closes, those that differ from the general ones are written. After it, all go back to the general ones.
- While a video is open, a change of these properties is its own and never reaches `settings.json`.
- Tracks are compared as options, which say `auto` until the user chooses one, so a track that mpv has chosen is not remembered.
- A crop is not remembered, as only the app sets one.
