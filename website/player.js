// Karfunkel's window, rebuilt for the browser. Sizes, times and texts are those of the app (src/theme.rs, src/window, src/menus).
import { icons } from "./icons.js";
import { LANGUAGES, defaults, settings, shortcuts } from "./settings.js";

const CLIPS = [
  {
    title: "Sprite Fright",
    src: "media/sprite-fright.mp4",
    poster: "media/sprite-fright.jpg",
    length: 70.6,
    fps: 24,
    chapters: [[0, "A quiet morning"], [10.9, "Hikers in the bushes"], [29.4, "Greetings"], [39.5, "Peppermint tea"], [54, "Gone again"], [59.8, "A place to camp"]],
    subtitles: [["English", "en"], ["German", "de"], ["Italian", "it"], ["Portuguese", "pt"], ["Spanish", "es"]].map(([name, code]) => ({ name, src: `media/sprite-fright.${code}.srt` })),
  },
  { title: "Spring", src: "media/spring.mp4", poster: "media/spring.jpg", length: 26, fps: 24, chapters: [], subtitles: [] },
  { title: "Wing It!", src: "media/wing-it.mp4", poster: "media/wing-it.jpg", length: 24, fps: 24, chapters: [], subtitles: [] },
];
const BANDS = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
const PRESETS = {
  Flat: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
  Bass: [6, 5, 4, 2, 0, 0, 0, 0, 0, 0],
  Voice: [-4, -3, -1, 0, 2, 4, 4, 3, 1, 0],
  Treble: [0, 0, 0, 0, 0, 1, 2, 4, 5, 6],
};
const COLOURS = [
  ["Brightness", "Makes the whole picture lighter or darker, even what is black."],
  ["Contrast", "Makes light parts lighter and dark ones darker. Good for videos that look flat."],
  ["Saturation", "How strong the colours are. All the way to the left, the picture is black and white."],
  ["Gamma", "Makes the middle tones lighter or darker. Good for dark scenes, as black stays black."],
  ["Hue", "Shifts all colours, for example when faces look green or purple."],
];
// What the formats of the converter can hold.
const CONTAINERS = {
  MP4: { video: ["H.264", "H.265", "AV1", "VP9", "Copy", "Remove"], sound: ["AAC", "Opus", "MP3", "FLAC", "Copy", "Remove"] },
  MKV: { video: ["H.264", "H.265", "AV1", "VP9", "Copy", "Remove"], sound: ["AAC", "Opus", "MP3", "FLAC", "Copy", "Remove"] },
  WebM: { video: ["VP9", "AV1", "Copy", "Remove"], sound: ["Opus", "Copy", "Remove"] },
  MOV: { video: ["H.264", "H.265", "Copy", "Remove"], sound: ["AAC", "MP3", "Copy", "Remove"] },
};
const ASPECTS = { Automatic: 0, "16:9": 16 / 9, "4:3": 4 / 3, "2.39:1": 2.39, "1:1": 1 };
const SPEEDS = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 1.75, 2];
const PITCH = 144;
// How pages of a menu come in, and everything else that fades (src/widgets/fade.rs): fast at first, then settling.
const TURN = "cubic-bezier(.215,1,.36,1)", EASE = "cubic-bezier(.333,1,.667,1)";

const calm = matchMedia("(prefers-reduced-motion: reduce)");
const clamp = (value, least, most) => Math.min(Math.max(value, least), most);

export function timeText(seconds, precise) {
  const whole = Math.max(0, precise ? Math.round(seconds * 10) / 10 : Math.floor(seconds));
  const [hours, minutes, rest] = [Math.floor(whole / 3600), Math.floor(whole / 60) % 60, whole % 60];
  const last = precise ? rest.toFixed(1).padStart(4, "0") : String(rest).padStart(2, "0");
  return hours ? `${hours}:${String(minutes).padStart(2, "0")}:${last}` : `${minutes}:${last}`;
}

export function parseSrt(text) {
  const seconds = (time) => time.trim().replace(",", ".").split(":").reduce((sum, part) => sum * 60 + Number(part), 0);
  return text.replace(/^\uFEFF/, "").replace(/\r/g, "").split(/\n{2,}/).flatMap((block) => {
    const lines = block.trim().split("\n");
    const at = lines.findIndex((line) => line.includes("-->"));
    if (at < 0) return [];
    const [start, end] = lines[at].split("-->").map((time) => seconds(time.trim().split(" ")[0]));
    const words = lines.slice(at + 1).join("\n").replace(/<[^>]+>|\{\\[^}]+\}/g, "");
    return Number.isFinite(start) && Number.isFinite(end) && words ? [{ start, end, text: words }] : [];
  });
}

const svgOf = (box, size, path, className) => `<svg class="${className}" viewBox="${box}" width="${size}" height="${size}" aria-hidden="true"><path d="${path}"/></svg>`;

// An icon as a letter of the app's own font where the computer has it, and else as a drawing of the same size.
const icon = (name, size = 17) => {
  const [glyph, frame, path] = icons[name];
  return `<i class="kf-icon" style="--s:${size}px" data-glyph="${glyph}" aria-hidden="true">${svgOf(frame, size, path, "kf-drawing")}</i>`;
};

// The icons that move, drawn as in the app (src/widgets/shapes.rs). Each corner has its x, its y and its radius.
const CORNER = 0.06;
function rounded(corners) {
  const near = ([x, y, radius], [toX, toY]) => {
    const part = Math.min(radius / Math.hypot(toX - x, toY - y), 0.5);
    return `${(x + (toX - x) * part).toFixed(4)} ${(y + (toY - y) * part).toFixed(4)}`;
  };
  return `${corners.map((corner, index) => `${index ? "L" : "M"}${near(corner, corners.at(index - 1))}Q${corner[0]} ${corner[1]} ${near(corner, corners[(index + 1) % corners.length])}`).join("")}Z`;
}
// The two halves with the x and y of each corner as play and as pause, and its radius as play.
const HALVES = [
  [[-0.27, -0.43, -0.33, -0.38, CORNER], [0.11, -0.215, -0.1, -0.38, 0], [0.11, 0.215, -0.1, 0.38, 0], [-0.27, 0.43, -0.33, 0.38, CORNER]],
  [[0.11, -0.215, 0.1, -0.38, 0], [0.465, -0.014, 0.33, -0.38, CORNER], [0.465, 0.014, 0.33, 0.38, CORNER], [0.11, 0.215, 0.1, 0.38, 0]],
];
const playPause = (pause) => HALVES.map((half) => rounded(half.map(([x, y, barX, barY, radius]) => [x + (barX - x) * pause, y + (barY - y) * pause, radius + (CORNER - radius) * pause]))).join("");
const ARROWS = [-0.48, 0.02].map((x) => rounded([[x, -0.34, CORNER], [x + 0.5, 0, CORNER], [x, 0.34, CORNER]])).join("");
const ROUND_ARROW = (() => {
  const [start, neck, tip, radius, line, head] = [0.15, 0.95, 1.03, 0.72, 0.045, 0.17];
  const corner = (turn, far, rounding) => [Math.sin(turn * 2 * Math.PI) * far, -Math.cos(turn * 2 * Math.PI) * far, rounding];
  const side = (far) => Array.from({ length: 49 }, (_, step) => corner(start + ((neck - start) * step) / 48, far, step ? 0 : line));
  return rounded([...side(radius + line), corner(neck, radius + head, CORNER), corner(tip, radius, CORNER), corner(neck, radius - head, CORNER), ...side(radius - line).reverse()]);
})();

// Builds an element; functions become listeners, `html` is only ever used with texts from this file.
function el(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (value === undefined || value === false) continue;
    if (typeof value === "function") node.addEventListener(key, value);
    else if (key === "html") node.innerHTML = value;
    else if (key === "text") node.textContent = value;
    else node.setAttribute(key, value === true ? "" : value);
  }
  node.append(...children.filter((child) => child !== undefined && child !== null));
  return node;
}

export function mount(root) {
  const video = root.querySelector("video");
  video.removeAttribute("controls");
  video.muted = true;
  root.tabIndex = 0;
  root.setAttribute("role", "region");
  root.setAttribute("aria-label", "Karfunkel, a version to try in the browser");

  const list = [...CLIPS];
  const state = {
    clip: list[0], remaining: false, track: list[0].subtitles[0], replayUntil: null, subDelay: 0, subSize: 1, subPosition: 0,
    repeat: "Off", from: null, to: null, colours: [0, 0, 0, 0, 0], aspect: "Automatic", rotate: 0, fill: false,
    gains: [...PRESETS.Flat], channels: "Automatic", audioDelay: 0, even: false, boost: false, volume: 100, stats: false, idle: false,
  };
  // What is chosen in the settings, and in the menus where only the app can do it.
  const chosen = {
    ...defaults, ownStyle: true, output: "Default", spoken: "Automatic", translate: false, upscaler: "Off", chroma: "Off", sharpen: 0, motion: "Off",
    lock: false, deinterlace: "Off", toneMapping: "Automatic", peak: "Automatic", crop: false, deband: false,
    format: "MP4", video: "H.264", sound: "AAC", quality: "Balanced", height: "Original", hardware: true,
  };
  const watched = new Map([[list[1], 11], [list[2], 7]]);
  new FontFace("kf-icons", 'local("Segoe Fluent Icons")').load().then((font) => { document.fonts.add(font); root.classList.add("has-glyphs"); }, () => { /* The drawings stay. */ });

  // ---------- the window ----------
  const button = (name, label, click, extra = {}) => el("button", { type: "button", class: "kf-button", "aria-label": label, html: icon(name), click, ...extra });
  const caption = (name, label, click, extra = {}) => el("button", { type: "button", "aria-label": label, html: icon(name, 10), click, ...extra });

  const title = el("span", { class: "kf-name" });
  const pin = caption("pin", "Keep on top while you scroll", () => setPinned(!root.classList.contains("is-pinned")), { "aria-pressed": "false" });
  const maximize = caption("maximize", "Maximise", () => setMaximized(!root.classList.contains("is-maximized")));
  const titleBar = el("div", { class: "kf-title", dblclick: (event) => event.target.closest("button") || setMaximized(!root.classList.contains("is-maximized")) },
    title, pin, caption("minimize", "Minimise", () => setMinimized(true)), maximize, caption("close", "Close", () => close(), { class: "kf-close" }));

  const subtitles = el("p", { class: "kf-subtitles" }, el("span"));
  const osd = el("p", { class: "kf-osd", role: "status" });
  const stats = el("pre", { class: "kf-stats", hidden: true });
  const flash = el("div", { class: "kf-flash", "aria-hidden": "true" });
  const buffering = el("p", { class: "kf-panel kf-buffering", text: "Buffering…", hidden: true });

  const segments = el("div", { class: "kf-segments" });
  const thumb = el("i", { class: "kf-thumb" });
  const loop = el("i", { class: "kf-loop", hidden: true });
  const seek = el("div", { class: "kf-seek", role: "slider", tabindex: "0", "aria-label": "Position", "aria-valuemin": "0" }, segments, loop, thumb);
  const playButton = el("button", { type: "button", class: "kf-button", html: svgOf("-.5 -.5 1 1", 19, playPause(0), "kf-play") + icon("replay"), click: () => toggle() });
  const muteButton = button("vol2", "Mute", () => setMuted(!video.muted));
  const volume = el("input", { type: "range", min: "0", max: "100", value: "100", "aria-label": "Volume", input: () => setVolume(Number(volume.value)) });
  const clock = el("button", { type: "button", class: "kf-time", "aria-label": "Show the time left", click: () => { state.remaining = !state.remaining; draw(); } });
  const menuButton = (name, label, page) => button(name, label, () => (menu.page === page ? menu.close() : menu.open(page, menuButtons[page])), { "aria-haspopup": "true", "aria-expanded": "false", class: `kf-button kf-open-${page}` });
  const menuButtons = { subtitles: menuButton("subtitles", "Subtitles", "subtitles"), audio: menuButton("audio", "Audio", "audio"), picture: menuButton("picture", "Picture", "picture"), main: menuButton("menu", "Menu", "main") };
  const fullscreen = button("fullscreen", "Fullscreen", () => toggleFullscreen());
  const controls = el("div", { class: "kf-controls" }, playButton, button("next", "Next file", () => step(1), { class: "kf-button kf-next" }),
    el("div", { class: "kf-volume" }, muteButton, volume), clock, el("span", { class: "kf-space" }), ...Object.values(menuButtons), fullscreen);
  const card = el("div", { class: "kf-panel kf-card", hidden: true }, el("canvas", { width: "352", height: "148" }), el("b"), el("span"));
  const strip = el("div", { class: "kf-strip", hidden: true }, el("div", { class: "kf-frames" }), el("i"), el("b", { class: "kf-panel" }), button("close", "Close the strip of frames", () => closeStrip(), { html: icon("close", 11) }));
  const bar = el("div", { class: "kf-bar" }, seek, controls);
  const popover = el("div", { class: "kf-panel kf-popover", role: "dialog", "aria-label": "Menu", hidden: true });
  const backdrop = el("div", { class: "kf-backdrop", hidden: true, click: (event) => event.target === backdrop && sheet.close() });
  const toast = el("p", { class: "kf-panel kf-toast", role: "status" });
  const start = el("div", { class: "kf-start", hidden: true });
  const gear = button("menu", "Menu", () => (menu.page ? menu.close() : menu.open("main", gear)), { class: "kf-button kf-gear", "aria-haspopup": "true" });
  let adding = false;
  const file = el("input", { type: "file", accept: "video/*,audio/*,.mkv,.srt", hidden: true, change: () => { if (file.files[0]) openFile(file.files[0], adding); file.value = ""; } });
  const pickFile = (add = false) => { adding = add; file.click(); };
  const explanation = el("p", { class: "kf-explanation", role: "tooltip", hidden: true });
  const screen = el("div", { class: "kf-screen" }, subtitles, osd, stats, flash, buffering);
  const dock = el("button", { type: "button", class: "kf-dock", hidden: true, click: () => setMinimized(false) }, el("img", { src: "karfunkel.svg", alt: "", width: "72", height: "72" }), el("span", { text: "Karfunkel is minimised. Bring it back" }));
  root.append(screen, el("div", { class: "kf-shade", "aria-hidden": "true" }), strip, bar, card, start, popover, backdrop, titleBar, toast, explanation, file);
  root.after(dock);

  const length = () => (Number.isFinite(video.duration) && video.duration) || state.clip.length || 0;
  const report = (kind) => root.dispatchEvent(new CustomEvent("karfunkel", { detail: kind, bubbles: true }));

  // ---------- pictures of other moments, from a second video ----------
  const frames = {
    probe: el("video", { preload: "auto", playsinline: true, muted: true }), cache: new Map(), wanted: null, busy: false,
    load(src) { this.cache.clear(); this.wanted = null; this.src = src; this.busy = false; this.probe.removeAttribute("src"); },
    // Opens the file, so that the first picture doesn't have to wait for it.
    warm() { if (this.src && !this.probe.getAttribute("src")) { this.probe.muted = true; this.probe.src = this.src; } },
    // `show` gets the picture, unless something else is wanted by then.
    want(time, show) { this.wanted = { time, show }; this.next(); },
    async next() {
      if (this.busy) return;
      const job = this.wanted ?? this.more?.();
      if (!job) return;
      this.wanted = null;
      this.busy = true;
      const src = this.src;
      this.warm();
      await seekTo(this.probe, clamp(job.time, 0.01, Math.max(length() - 0.05, 0.01)));
      if (src === this.src && this.probe.readyState >= 2) job.show(this.probe);
      this.busy = false;
      if (src === this.src) this.next();
    },
  };
  function seekTo(target, time) {
    return new Promise((done) => {
      const timer = setTimeout(done, 1500);
      target.addEventListener("seeked", () => { clearTimeout(timer); done(); }, { once: true });
      const go = () => { target.currentTime = time; };
      if (target.readyState >= 1) go(); else target.addEventListener("loadedmetadata", go, { once: true });
    });
  }
  function paint(canvas, source, height) {
    const shape = source.videoWidth / source.videoHeight || 16 / 9;
    const scale = Math.min(devicePixelRatio || 1, 2);
    canvas.height = height * scale;
    canvas.width = height * shape * scale;
    canvas.getContext("2d").drawImage(source, 0, 0, canvas.width, canvas.height);
  }

  // ---------- playback ----------
  function openClip(clip, at = 0, play = true) {
    if (!state.idle && video.currentTime > 1) watched.set(state.clip, video.currentTime);
    if (!list.includes(clip)) list.unshift(clip);
    const other = frames.src !== clip.src;
    Object.assign(state, { clip, idle: false, replayUntil: null, from: null, to: null });
    if (other) {
      state.track = clip.subtitles[0];
      video.poster = clip.poster ?? "";
      if (video.getAttribute("src") !== clip.src) video.src = clip.src;
      frames.load(clip.src);
    }
    clip.subtitles.forEach(loadSubtitles);
    closeStrip();
    hideCard();
    start.hidden = true;
    root.classList.remove("is-idle");
    title.textContent = clip.title;
    drawChapters();
    if (at || !other) video.currentTime = at;
    if (play) video.play().catch(() => {});
    else video.pause();
    draw();
  }
  async function loadSubtitles(track) {
    if (track.cues) return;
    track.cues = [];
    try {
      const answer = await fetch(track.src);
      if (answer.ok) track.cues = parseSrt(await answer.text());
    } catch { /* The film plays on without them. */ }
  }
  function openFile(picked, add) {
    if (/\.srt$/i.test(picked.name)) {
      return picked.text().then((text) => {
        const track = { name: picked.name.replace(/\.srt$/i, ""), cues: parseSrt(text) };
        if (!track.cues.length) return tell("There are no subtitles in this file.", "warning");
        state.clip.subtitles.push(track);
        state.track = track;
        say(`Subtitles: ${track.name}`);
      });
    }
    const clip = { title: picked.name.replace(/\.[^.]+$/, ""), file: picked, src: URL.createObjectURL(picked), chapters: [], subtitles: [], own: true };
    if (add) { list.push(clip); return say(`Added: ${clip.title}`); }
    setMuted(false);
    openClip(clip);
  }
  function close() {
    watched.set(state.clip, video.currentTime);
    video.pause();
    menu.close();
    sheet.close();
    setMaximized(false);
    if (document.fullscreenElement) document.exitFullscreen();
    state.idle = true;
    root.classList.add("is-idle");
    title.textContent = "Karfunkel";
    start.hidden = false;
    drawStart();
  }
  const ended = () => video.ended || (length() && video.currentTime >= length() - 0.02);
  function toggle() {
    if (state.idle) return;
    closeStrip();
    wake();
    if (ended()) video.currentTime = 0;
    if (video.paused) video.play().catch(() => {}); else video.pause();
    pulse(video.paused);
    report(video.paused ? "pause" : "play");
  }
  function step(by) {
    const next = list[list.indexOf(state.clip) + by];
    if (next) openClip(next); else say(by > 0 ? "No next file" : "No previous file");
  }
  function seekBy(seconds, label = true) {
    if (state.idle) return;
    video.currentTime = clamp(video.currentTime + seconds, 0, length());
    if (label) jump(seconds);
    draw();
  }
  function chapterBy(by) {
    const chapters = state.clip.chapters;
    const now = chapters.findLastIndex(([time]) => time <= video.currentTime + 0.05);
    const next = chapters[clamp(now + by, 0, chapters.length - 1)];
    if (!next) return say("No chapters");
    video.currentTime = next[0] + 0.01;
    jump(by, true);
    say(`Chapter: ${next[1]}`);
  }
  function setSpeed(speed) {
    video.playbackRate = clamp(Math.round(speed * 100) / 100, 0.25, 4);
    video.preservesPitch = chosen.pitch;
    say(`Speed: ${video.playbackRate.toFixed(2)}×`);
    report("speed");
  }
  function setMuted(muted) {
    video.muted = muted;
    wake();
    draw();
    report(muted ? "mute" : "sound");
  }
  function setVolume(percent) {
    state.volume = clamp(percent, 0, state.boost ? 200 : 100);
    video.muted = false;
    applySound();
    draw();
  }
  // Jumps back and shows subtitles up to where you were; pressed again, it goes back further.
  function whatDidTheySay() {
    if (state.idle) return;
    if (!state.clip.subtitles.length) return tell("This video has no subtitles. The real Karfunkel can create them while it plays.");
    state.replayUntil = Math.max(state.replayUntil ?? 0, video.currentTime);
    state.replayTrack = state.track ?? state.clip.subtitles[0];
    seekBy(-8);
    wake();
    video.play().catch(() => {});
    report("replay");
  }
  async function screenshot() {
    const canvas = el("canvas", { width: video.videoWidth, height: video.videoHeight });
    canvas.getContext("2d").drawImage(video, 0, 0);
    const blob = await new Promise((done) => canvas.toBlob(done));
    if (!blob) return tell("This picture can't be saved.", "warning");
    const name = `${state.clip.title} ${timeText(video.currentTime).replaceAll(":", "-")}.png`;
    const link = el("a", { href: URL.createObjectURL(blob), download: name });
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 10000);
    tell(`Saved as ${name}`, "camera");
  }

  // ---------- sound: only set up once something needs it ----------
  let sound;
  const wake = () => sound?.context.resume();
  function soundGraph() {
    if (sound) return sound;
    const context = new AudioContext();
    const source = context.createMediaElementSource(video);
    const bands = BANDS.map((frequency) => new BiquadFilterNode(context, { type: "peaking", frequency, Q: 1.4 }));
    const channels = new GainNode(context);
    const delay = new DelayNode(context, { maxDelayTime: 5 });
    const even = new DynamicsCompressorNode(context, { threshold: 0, ratio: 1 });
    const gain = new GainNode(context);
    [source, ...bands, channels, delay, even, gain, context.destination].reduce((from, to) => (from.connect(to), to));
    return (sound = { context, bands, channels, delay, even, gain });
  }
  function applySound() {
    const plain = state.gains.every((gain) => !gain) && state.channels !== "Mono" && !state.audioDelay && !state.even && state.volume <= 100;
    video.volume = Math.min(state.volume, 100) / 100;
    if (plain && !sound) return;
    const { bands, channels, delay, even, gain } = soundGraph();
    bands.forEach((band, index) => { band.gain.value = state.gains[index]; });
    Object.assign(channels, state.channels === "Mono" ? { channelCountMode: "explicit", channelCount: 1 } : { channelCountMode: "max", channelCount: 2 });
    delay.delayTime.value = state.audioDelay;
    even.threshold.value = state.even ? -42 : 0;
    even.ratio.value = state.even ? 6 : 1;
    gain.gain.value = (state.even ? 1.8 : 1) * Math.max(state.volume / 100, 1);
    wake();
  }

  // ---------- picture ----------
  const gamma = el("div", { class: "kf-filters", "aria-hidden": "true", html: '<svg width="0" height="0"><filter id="kf-gamma" color-interpolation-filters="sRGB"><feComponentTransfer><feFuncR type="gamma"/><feFuncG type="gamma"/><feFuncB type="gamma"/></feComponentTransfer></filter></svg>' });
  root.append(gamma);
  function applyPicture() {
    const [brightness, contrast, saturation, middle, hue] = state.colours.map((value) => value / 100);
    gamma.querySelectorAll("feFuncR, feFuncG, feFuncB").forEach((part) => part.setAttribute("exponent", String(8 ** -middle)));
    video.style.filter = state.colours.some(Boolean)
      ? `brightness(${1 + brightness}) contrast(${1 + contrast}) saturate(${1 + saturation}) hue-rotate(${hue * 180}deg)${middle ? " url(#kf-gamma)" : ""}` : "";
    const [width, height] = [root.clientWidth, root.clientHeight];
    const natural = video.videoWidth / video.videoHeight || width / height;
    const shape = ASPECTS[state.aspect] || natural;
    const turned = state.rotate % 180 !== 0;
    const [roomWide, roomHigh] = turned ? [height, width] : [width, height];
    const fits = roomWide / roomHigh > shape ? roomHigh : roomWide / shape;
    const fills = roomWide / roomHigh > shape ? roomWide / shape : roomHigh;
    // The window follows the film's shape up to a rounded pixel, which shouldn't show as a line of black.
    const high = state.fill || Math.abs(roomWide / roomHigh / shape - 1) < 0.01 ? fills : fits;
    Object.assign(video.style, { width: `${high * shape}px`, height: `${high}px`, transform: `translate(-50%, -50%) rotate(${state.rotate}deg)` });
  }

  // ---------- what the window shows ----------
  let shown = {};
  function draw() {
    const [now, all] = [video.currentTime, length()];
    const place = all ? clamp(now / all, 0, 1) : 0;
    thumb.style.setProperty("--x", place);
    let ahead = 0;
    for (let index = 0; index < video.buffered.length; index++) if (video.buffered.start(index) <= now + 0.1) ahead = video.buffered.end(index) / all;
    for (const part of segments.children) for (const [name, to] of [["--f", place], ["--b", ahead], ["--h", hovered]]) part.style.setProperty(name, clamp((to - part.from) / (part.to - part.from), 0, 1));
    const text = `${state.remaining ? `−${timeText(all - now)}` : timeText(now)} / ${timeText(all)}`;
    if (text !== shown.text) {
      clock.textContent = shown.text = text;
      seek.setAttribute("aria-valuemax", Math.round(all));
      seek.setAttribute("aria-valuenow", Math.round(now));
      seek.setAttribute("aria-valuetext", `${timeText(now)} of ${timeText(all)}`);
    }
    const loud = video.muted ? 0 : state.volume;
    const look = [video.paused, ended(), loud, state.boost].join();
    if (look !== shown.look) {
      shown.look = look;
      playButton.classList.toggle("is-ended", Boolean(ended()));
      morph(video.paused ? 0 : 1);
      playButton.setAttribute("aria-label", ended() ? "Play again" : video.paused ? "Play" : "Pause");
      muteButton.innerHTML = icon(!loud ? "muted" : loud < 34 ? "vol0" : loud < 67 ? "vol1" : "vol2");
      muteButton.setAttribute("aria-label", video.muted ? "Unmute" : "Mute");
      volume.max = state.boost ? 200 : 100;
      volume.value = loud;
      volume.style.setProperty("--f", loud / volume.max);
      root.classList.toggle("is-paused", video.paused);
    }
    drawSubtitles(now);
  }
  // The play button turns into the one for pausing and back.
  let pause = 0, morphing;
  function morph(to) {
    const [from, begun] = [pause, performance.now()];
    cancelAnimationFrame(morphing);
    const frame = () => {
      const part = calm.matches ? 1 : Math.min((performance.now() - begun) / 180, 1);
      pause = from + (to - from) * (1 - (1 - part) ** 3);
      playButton.querySelector(".kf-play path").setAttribute("d", playPause(pause));
      if (part < 1) morphing = requestAnimationFrame(frame);
    };
    frame();
  }
  function drawSubtitles(now) {
    if (state.replayUntil !== null && now >= state.replayUntil) state.replayUntil = null;
    const track = state.replayUntil === null ? state.track : state.replayTrack;
    const text = (track?.cues ?? []).filter(({ start: from, end }) => from <= now - state.subDelay && now - state.subDelay < end).map((cue) => cue.text).join("\n");
    if (text !== shown.subtitles) subtitles.firstChild.textContent = shown.subtitles = text;
    subtitles.classList.toggle("is-boxed", chosen.box);
    subtitles.style.color = chosen.colour;
    subtitles.style.setProperty("--outline", chosen.outline / defaults.outline);
    subtitles.style.setProperty("--size", (state.subSize * chosen.size) / defaults.size);
    subtitles.style.setProperty("--up", state.subPosition / 100);
  }
  function drawChapters() {
    const all = length() || 1;
    const starts = state.clip.chapters.length ? state.clip.chapters.map(([time]) => time / all) : [0];
    segments.replaceChildren(...starts.map((from, index) => {
      const to = starts[index + 1] ?? 1;
      return Object.assign(el("i", { style: `left:${from * 100}%;right:${(1 - to) * 100}%` }), { from, to });
    }));
    loop.hidden = state.from === null;
    if (!loop.hidden) Object.assign(loop.style, { left: `${(state.from / all) * 100}%`, right: `${(1 - (state.to ?? all) / all) * 100}%` });
  }
  function drawStats() {
    stats.hidden = !state.stats || state.idle;
    if (stats.hidden) return;
    const quality = video.getVideoPlaybackQuality?.() ?? { totalVideoFrames: 0, droppedVideoFrames: 0 };
    const ahead = video.buffered.length ? video.buffered.end(video.buffered.length - 1) - video.currentTime : 0;
    const chapter = state.clip.chapters.findLast(([time]) => time <= video.currentTime);
    stats.textContent = [
      `File: ${state.clip.title}`, chapter && `Chapter: ${chapter[1]}`, `Resolution: ${video.videoWidth} x ${video.videoHeight}`,
      `Window: ${root.clientWidth} x ${root.clientHeight}`, `Speed: ${video.playbackRate.toFixed(2)}`, `Frames: ${quality.totalVideoFrames}`,
      `Dropped frames: ${quality.droppedVideoFrames}`, `Buffered: ${Math.max(ahead, 0).toFixed(1)} s`,
    ].filter(Boolean).join("\n");
  }
  function drawStart() {
    const open = el("button", { type: "button", class: "kf-push is-primary", text: "Open file", click: () => pickFile() });
    if (!chosen.recent || !list.length) {
      return start.replaceChildren(el("div", { class: "kf-empty", html: icon("video", 40) }, el("span", { text: "Drop a video here" }), "or", open), gear);
    }
    const cards = list.slice(0, 6).map((clip) => {
      const at = Math.max((watched.get(clip) ?? 0) - 5, 0);
      const share = (watched.get(clip) ?? 0) / (clip.length || clip.seen || 1);
      const picture = clip.poster ? `background-image:url("${clip.poster}")` : "";
      return el("div", { class: "kf-recent" },
        el("button", { type: "button", style: picture, "aria-label": `${clip.title}, ${at ? `continue at ${timeText(at)}` : "play"}`, click: () => { openClip(clip, at); root.focus({ preventScroll: true }); } },
          el("span", { text: at ? `Continue at ${timeText(at)}` : "Play" }), el("i", { style: `--f:${clamp(share, 0, 1)}` })),
        el("button", { type: "button", class: "kf-over", text: "Start over", click: () => { openClip(clip); root.focus({ preventScroll: true }); } }),
        el("b", { text: clip.title }));
    });
    if (!calm.matches) for (const each of cards) each.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 250 });
    start.replaceChildren(el("div", { class: "kf-open" }, open, el("span", { text: "or drop a video here" })), el("div", { class: "kf-recents" }, ...cards), gear);
  }

  let sayTimer, tellTimer;
  function say(text) {
    osd.textContent = text;
    osd.classList.add("is-shown");
    clearTimeout(sayTimer);
    sayTimer = setTimeout(() => osd.classList.remove("is-shown"), 1200);
  }
  function tell(text, name = "info") {
    toast.innerHTML = icon(name, 16);
    toast.append(el("span", { text }));
    toast.classList.add("is-shown");
    clearTimeout(tellTimer);
    tellTimer = setTimeout(() => toast.classList.remove("is-shown"), 6000);
  }
  const needsApp = (what) => () => { menu.close(); sheet.close(); tell(`${what} only the real Karfunkel can do.`); report("download"); };

  // What can be chosen here without any effect is only said once.
  let told = false;
  function choose(key, value) {
    chosen[key] = value;
    if (effects[key]) return effects[key](value);
    if (!told) tell("You can look through every option here. Most of them only take effect in the real Karfunkel.");
    told = true;
  }
  const effects = {
    recent: () => { if (state.idle) drawStart(); },
    pinWhilePlaying: () => place(),
    speed: (speed) => setSpeed(speed),
    step: () => {},
    pitch: (on) => { video.preservesPitch = on; },
    size: () => drawSubtitles(video.currentTime), colour: () => drawSubtitles(video.currentTime), outline: () => drawSubtitles(video.currentTime), box: () => drawSubtitles(video.currentTime),
  };

  // A disc that appears quickly, stays for a moment and fades, and grows all the while, slower and slower.
  const FLASH = Array.from({ length: 31 }, (_, index) => {
    const part = index / 30;
    return { opacity: clamp(Math.min(part / 0.2, (1 - part) / 0.5), 0, 1), transform: `scale(${1 - 0.4 * (1 - part) ** 3})` };
  });
  const disc = (path) => svgOf("-1 -1 2 2", 76, path, "kf-shape");
  function pulse(pauses) {
    if (calm.matches) return;
    arrow = null;
    flash.className = "kf-flash";
    flash.innerHTML = disc(playPause(pauses ? 1 : 0));
    flash.animate(FLASH, { duration: 600 });
  }
  let series = { at: 0, sum: 0 }, arrow = null;
  // Whether a key is down, and whether it already repeats. The icon stays for as long.
  let held = false, repeats = false;
  // `seconds` is how far it went, or only a direction for a chapter.
  function jump(seconds, chapter) {
    const now = performance.now();
    const goesOn = now - series.at < 1000 && series.sum * seconds > 0;
    series = { at: now, sum: (goesOn ? series.sum : 0) + seconds };
    if (calm.matches) return;
    const side = Math.sign(seconds);
    const label = () => {
      const text = flash.querySelector("b") ?? flash.appendChild(el("b"));
      text.textContent = `${side > 0 ? "+" : "−"}${Math.round(Math.abs(series.sum) * 10) / 10}s`;
      text.style.fontSize = "";
      text.style.fontSize = `${Math.min(17.5, (17.5 * 40) / text.offsetWidth)}px`;
    };
    const done = arrow?.side === side ? arrow.growing.currentTime / 600 : 1;
    if (repeats && done < 1) return chapter || label();
    // Pressed again, it grows anew without disappearing first, and the round arrow gets another push.
    const turns = 1 + (done < 1 ? arrow.turns * Math.max(1 - (now - arrow.at) / 400, 0) ** 3 : 0);
    flash.className = `kf-flash ${side > 0 ? "is-right" : "is-left"}`;
    flash.innerHTML = disc(chapter ? ARROWS : ROUND_ARROW);
    const shape = flash.firstChild;
    const moves = (from) => Array.from({ length: 13 }, (_, index) => ({ transform: `scaleX(${side}) ${from((1 - index / 12) ** 3)}` }));
    shape.style.transform = `scaleX(${side})`;
    if (chapter) shape.animate(moves((left) => `translateX(${-13.3 * left}px)`), { duration: 600 });
    else {
      shape.animate(moves((left) => `rotate(${-360 * turns * left}deg)`), { duration: 400 });
      label();
    }
    arrow?.growing.cancel();
    arrow = { side, turns, at: now, growing: flash.animate(FLASH, { duration: 600 }) };
    arrow.growing.currentTime = 120 * Math.min((1 - done) / 0.5, 1);
  }

  // ---------- seek bar, hover card and the strip of frames ----------
  let dragging = null, target = null, hovered = 0;
  const placeAt = (event) => {
    const box = seek.getBoundingClientRect();
    return clamp((event.clientX - box.left) / box.width, 0, 1) * length();
  };
  function scrub(time) {
    target = clamp(time, 0, length());
    if (!video.seeking) { video.currentTime = target; target = null; }
    draw();
  }
  video.addEventListener("seeked", () => { if (target !== null) scrub(target); draw(); });

  function showCard(event) {
    hovered = placeAt(event) / (length() || 1);
    if (video.paused) draw();
    if (!strip.hidden || state.idle || event.pointerType === "touch" && !dragging) return hideCard();
    const time = placeAt(event);
    // It starts without the picture of the last time.
    if (card.hidden && !card.getAnimations().length) card.firstChild.hidden = true;
    card.hidden = false;
    const chapter = state.clip.chapters.findLast(([from]) => from <= time);
    card.children[1].textContent = timeText(time);
    card.children[2].textContent = chapter?.[1] ?? "";
    const placeCard = () => {
      const box = root.getBoundingClientRect();
      const half = card.offsetWidth / 2;
      card.style.setProperty("--x", `${clamp(event.clientX - box.left, half + 8, box.width - half - 8) - half}px`);
    };
    placeCard();
    if (video.videoWidth) frames.want(time, (source) => {
      if (card.hidden) return;
      paint(card.firstChild, source, Math.min(132, 176 / (source.videoWidth / source.videoHeight)));
      if (card.firstChild.hidden) { card.firstChild.hidden = false; placeCard(); }
    });
  }
  const hideCard = () => { card.hidden = true; hovered = 0; if (video.paused) draw(); };

  seek.addEventListener("pointermove", (event) => {
    if (!dragging) return showCard(event);
    const up = dragging.y - event.clientY;
    if (strip.hidden) {
      if (up > 40) { dragging.x = event.clientX; openStrip(); }
      else { scrub(placeAt(event)); showCard(event); }
    } else if (up < 12) closeStrip();
    else { moveStrip((event.clientX - dragging.x) * strip.step / PITCH); dragging.x = event.clientX; }
  });
  seek.addEventListener("pointerdown", (event) => {
    if (event.button) return;
    seek.setPointerCapture(event.pointerId);
    dragging = { y: event.clientY, x: event.clientX, plays: !video.paused };
    video.pause();
    root.classList.add("is-seeking");
    if (!strip.hidden) closeStrip();
    scrub(placeAt(event));
    showCard(event);
  });
  const drop = () => {
    if (!dragging) return;
    const { plays } = dragging;
    dragging = null;
    root.classList.remove("is-seeking");
    hideCard();
    if (plays && strip.hidden) video.play().catch(() => {});
    report("seek");
  };
  seek.addEventListener("pointerup", drop);
  seek.addEventListener("pointercancel", drop);
  seek.addEventListener("pointerleave", () => dragging || hideCard());

  // 90 frames at least, but never further apart than half a second in short clips.
  const stepFor = (all) => [5, 2, 1].find((seconds) => seconds * 90 <= all) ?? 0.5;
  function openStrip() {
    if (state.idle || !video.videoWidth) return;
    hideCard();
    menu.close();
    video.pause();
    strip.step = stepFor(length());
    strip.time = strip.before = video.currentTime;
    strip.hidden = false;
    frames.more = nextFrame;
    drawStrip();
    report("strip");
  }
  function closeStrip(back) {
    if (strip.hidden) return;
    cancelAnimationFrame(strip.sliding);
    strip.hidden = true;
    frames.more = null;
    if (back) scrub(strip.before);
  }
  function moveStrip(seconds) {
    strip.time = clamp(strip.time + seconds, 0, length());
    scrub(strip.time);
    drawStrip();
  }
  // A click goes there at once, and the pictures slide after it.
  function slideStrip(seconds) {
    const [from, begun] = [strip.time, performance.now()];
    const to = clamp(from + seconds, 0, length());
    scrub(to);
    (function slide() {
      const left = calm.matches ? 0 : Math.max(1 - (performance.now() - begun) / 250, 0) ** 3;
      strip.time = to + (from - to) * left;
      drawStrip();
      if (left) strip.sliding = requestAnimationFrame(slide);
    })();
  }
  const around = () => {
    const half = strip.clientWidth / 2;
    const first = Math.max(Math.floor((strip.time - (half / PITCH) * strip.step) / strip.step), 0);
    const last = Math.min(Math.ceil((strip.time + (half / PITCH) * strip.step) / strip.step), Math.ceil(length() / strip.step) - 1);
    return Array.from({ length: Math.max(last - first + 1, 0) }, (_, index) => first + index);
  };
  const keyOf = (index) => `${strip.step}:${index}`;
  function nextFrame() {
    if (strip.hidden) return null;
    const middle = strip.time / strip.step - 0.5;
    const index = around().filter((each) => !frames.cache.has(keyOf(each))).sort((a, b) => Math.abs(a - middle) - Math.abs(b - middle))[0];
    return index === undefined ? null : { time: (index + 0.5) * strip.step, show: (source) => {
      const canvas = el("canvas", { class: "kf-frame" });
      paint(canvas, source, 80);
      frames.cache.set(keyOf(index), canvas);
      drawStrip();
    } };
  }
  function drawStrip() {
    const holder = strip.firstChild;
    holder.style.transform = `translateX(${strip.clientWidth / 2 - (strip.time / strip.step) * PITCH}px)`;
    const wanted = around().map((index) => {
      const key = keyOf(index);
      const canvas = frames.cache.get(key) ?? (frames.cache.get(`empty ${key}`) ?? el("canvas", { class: "kf-frame" }));
      if (!frames.cache.has(key)) frames.cache.set(`empty ${key}`, canvas);
      canvas.style.left = `${index * PITCH}px`;
      return canvas;
    });
    for (const child of [...holder.children]) if (!wanted.includes(child)) child.remove();
    for (const child of wanted) if (child.parentNode !== holder) holder.append(child);
    strip.children[2].textContent = timeText(strip.time, true);
    frames.next();
  }
  strip.addEventListener("pointerdown", (event) => {
    if (event.target.closest("button")) return;
    strip.setPointerCapture(event.pointerId);
    cancelAnimationFrame(strip.sliding);
    strip.drag = { from: event.clientX, x: event.clientX };
  });
  strip.addEventListener("pointermove", (event) => {
    if (!strip.drag) return;
    moveStrip(-(event.clientX - strip.drag.x) * strip.step / PITCH);
    strip.drag.x = event.clientX;
  });
  strip.addEventListener("pointerup", (event) => {
    if (strip.drag && Math.abs(event.clientX - strip.drag.from) < 4) {
      const box = strip.getBoundingClientRect();
      slideStrip((event.clientX - box.left - box.width / 2) * strip.step / PITCH);
    }
    strip.drag = null;
  });
  strip.addEventListener("pointercancel", () => { strip.drag = null; });

  // ---------- explanations: once the mouse has rested for half a second, or the keys have ----------
  let waitingFor = null, explained, explainTimer;
  function explain(owner, still) {
    const text = owner?.dataset.tip;
    if (text !== waitingFor) { hideExplanation(); waitingFor = text; explained = false; }
    if (!text || explained || !still) return;
    clearTimeout(explainTimer);
    explainTimer = setTimeout(() => {
      if (!owner.isConnected) return;
      explained = true;
      explanation.textContent = text;
      explanation.hidden = false;
      const [at, room] = [owner.getBoundingClientRect(), narrow() ? { left: 0, top: 0, right: innerWidth, bottom: innerHeight } : root.getBoundingClientRect()];
      const [wide, high] = [explanation.offsetWidth, explanation.offsetHeight];
      const below = at.bottom + 4 + high <= room.bottom - 8;
      explanation.style.left = `${Math.max(Math.min(at.left, room.right - wide - 8), room.left + 8)}px`;
      explanation.style.top = `${below ? at.bottom + 4 : at.top - 4 - high}px`;
      if (!calm.matches) explanation.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 150 });
    }, 500);
  }
  function hideExplanation() {
    clearTimeout(explainTimer);
    explanation.hidden = true;
  }
  const ownerOf = (event) => event.target.closest?.("[data-tip]");
  root.addEventListener("pointermove", (event) => { if (event.pointerType !== "touch") explain(ownerOf(event), true); });
  root.addEventListener("pointerleave", () => explain(null));
  // After a click it only comes back when the mouse does.
  root.addEventListener("pointerdown", (event) => { explain(ownerOf(event)); hideExplanation(); explained = true; });
  root.addEventListener("focusin", (event) => { if (!root.classList.contains("by-mouse")) explain(ownerOf(event), true); });
  addEventListener("scroll", () => hideExplanation(), { capture: true, passive: true });

  // ---------- what menus and windows consist of ----------
  const mark = (name, size = 16) => el("span", { class: "kf-mark", html: name ? icon(name, size) : "" });
  const knob = () => el("span", { class: "kf-switch" });
  // A page is made anew after every change, but its switches still move there from where they were.
  function renew(holder, rebuild) {
    const switches = () => [...holder.querySelectorAll('[role="switch"]')];
    const was = new Map(switches().map((each) => [each.textContent, each.getAttribute("aria-checked")]));
    rebuild();
    for (const each of switches()) {
      const [before, now] = [was.get(each.textContent), each.getAttribute("aria-checked")];
      if (!before || before === now) continue;
      each.setAttribute("aria-checked", before);
      getComputedStyle(each.lastChild, "::before").transform; // Without this, the browser would never see the old place.
      each.setAttribute("aria-checked", now);
    }
  }
  const row = (name, text, value, click, extra = {}) =>
    el("button", { type: "button", class: "kf-row", click, "data-tip": extra.tip, role: extra.role, "aria-checked": extra.checked },
      mark(name, extra.size), el("span", { text }), extra.lock ? mark("lock", 12) : undefined, value && el("em", { text: value }), extra.more && el("span", { class: "kf-more", html: icon("forward", 10) }));
  const into = (name, text, value, page, tip, extra) => row(name, text, value, () => menu.push(page), { more: true, tip, ...extra });
  const choice = (text, detail, on, pick, name = on ? "check" : "") => {
    const node = row(name, text, "", () => { pick(); menu.refresh(); }, { role: "menuitemradio", checked: String(on), size: 14 });
    if (detail) { node.classList.add("is-tall"); node.children[1].append(el("small", { text: detail })); }
    return node;
  };
  // A page on which one value is chosen. Each is a name, or a name and what there is to say about it.
  const choices = (key, values) => () => values.map((each) => {
    const [name, detail] = [each].flat();
    return choice(name, detail, chosen[key] === name, () => choose(key, name));
  });
  const switchRow = (name, text, on, set, tip) => {
    const node = row(name, text, "", () => { set(!on); menu.refresh(); }, { role: "switch", checked: String(on), tip });
    node.append(knob());
    return node;
  };
  const line = () => el("hr");
  const note = (text) => el("p", { class: "kf-note", text });
  // `from` is where the coloured part begins.
  function slider(name, [least, most, by], value, set, from = least) {
    const fill = () => {
      const [a, b] = [from, Number(input.value)].map((each) => (each - least) / (most - least)).sort((x, y) => x - y);
      input.style.setProperty("--a", a);
      input.style.setProperty("--f", b);
    };
    const input = el("input", { type: "range", min: least, max: most, step: by, "aria-label": name, input: () => { set(Number(input.value)); fill(); } });
    input.value = value;
    fill();
    return input;
  }
  const sliderRow = (name, text, range, value, asText, set, tip, from) => {
    const shownValue = el("em", { text: asText(value) });
    return el("label", { class: "kf-slider", "data-tip": tip }, name ? mark(name) : undefined,
      el("span", {}, el("span", { text }), shownValue, slider(text, range, value, (now) => { set(now); shownValue.textContent = asText(now); }, from)));
  };
  const stepperRow = (name, text, value, asText, set, tip) => {
    const small = (glyph, label, next) => el("button", { type: "button", "aria-label": `${text}: ${label}`, html: icon(glyph, 12), click: () => { set(next); menu.refresh(); } });
    return el("div", { class: "kf-row kf-stepper", "data-tip": tip }, mark(name), el("span", { text }), value ? small("undo", "reset", 0) : undefined, small("minus", "less", value - 1), el("em", { text: asText }), small("plus", "more", value + 1));
  };
  // `values` are what can be chosen, or pairs of that and its name.
  const segmented = (label, values, current, pick) => el("div", { class: "kf-segmented", role: "group", "aria-label": label }, ...values.map((each) => {
    const [value, text] = Array.isArray(each) ? each : [each, String(each)];
    return el("button", { type: "button", text, "aria-pressed": String(value === current), click: () => pick(value) });
  }));
  const percent = (value) => `${Math.round(value * 100)} %`;
  const secondsText = (value) => `${Math.round(value * 10) / 10} s`.replace("-", "−");

  const pages = {
    main: () => {
      const { clip } = state;
      const chapter = clip.chapters.findLastIndex(([time]) => time <= video.currentTime);
      const first = [
        row("open", "Open file…", "", () => { menu.close(); pickFile(); }),
        row("link", "Open link from clipboard", "", needsApp("Opening links is something")),
        line(),
      ];
      const last = row("menu", "Settings", "", () => { menu.close(); sheet.open("settings"); });
      if (state.idle) return [...first, last];
      return [
        ...first,
        into("playlist", "Playlist", `${list.indexOf(clip) + 1} of ${list.length}`, "playlist", "What plays one after the other. Here you can add files, remove them or change their order."),
        into("speed", "Playback speed", speedName(video.playbackRate), "speed", "Plays the video slower or faster, for example to get through a lecture."),
        clip.chapters.length ? into("chapters", "Chapters", `${chapter + 1} of ${clip.chapters.length}`, "chapters", "The parts of this video. Choose one to jump to it.") : undefined,
        into("repeat", "Repeat", state.from !== null && state.to !== null ? "Section" : state.repeat, "repeat", "Plays the file or a section of it again and again."),
        line(),
        row("camera", "Take a screenshot", "", () => { menu.close(); screenshot(); }),
        row("convert", "Convert…", "", () => { menu.close(); sheet.open("convert"); }),
        row("share", "Share on the network", "Off", needsApp("Sharing with phones and TVs is something"), { more: true, tip: "Lets phones, TVs and other computers in your network watch this file in their browser." }),
        line(),
        into("info", "File details", "", "details", "What this file consists of: resolution, HDR, codecs, languages and bitrates."),
        row("stats", "Playback statistics", "", () => { state.stats = !state.stats; drawStats(); menu.close(); }),
        last,
      ];
    },
    playlist: () => [
      ...list.map((clip) => el("div", { class: "kf-entry" }, choice(clip.title, "", clip === state.clip, () => openClip(clip), clip === state.clip ? "play" : ""),
        el("button", { type: "button", "aria-label": `Remove ${clip.title}`, html: icon("close", 10), click: () => remove(clip) }))),
      line(),
      row("plus", "Add files…", "", () => pickFile(true)),
    ],
    speed: () => [
      sliderRow("", "Custom", [0.25, 4, 0.05], video.playbackRate, (value) => `${value.toFixed(2)}×`, setSpeed, "Any speed from a quarter to four times the normal one."),
      ...SPEEDS.map((speed) => choice(speedName(speed), "", video.playbackRate === speed, () => { setSpeed(speed); menu.back(); })),
    ],
    chapters: () => state.clip.chapters.map(([time, name], index) =>
      choice(name, timeText(time), index === state.clip.chapters.findLastIndex(([from]) => from <= video.currentTime), () => { video.currentTime = time + 0.01; })),
    repeat: () => {
      const section = state.from !== null && state.to !== null;
      const pick = (repeat) => () => { Object.assign(state, { repeat, from: null, to: null }); drawChapters(); };
      const set = (side) => () => { state[side] = video.currentTime; drawChapters(); menu.refresh(); };
      return [
        choice("Off", "", !section && state.repeat === "Off", pick("Off")),
        choice("The whole file", "", !section && state.repeat === "File", pick("File")),
        line(),
        row("start", "Section starts here", state.from === null ? "Not set" : timeText(state.from), set("from"), { tip: "Repeats only a part of the file. A click takes the current position as its start." }),
        row("end", "Section ends here", state.to === null ? "Not set" : timeText(state.to), set("to"), { tip: "A click takes the current position as the end of the part to repeat." }),
      ];
    },
    details: () => {
      const { clip } = state;
      const groups = [
        [clip.title, clip.file && ["File size", `${(clip.file.size / 1048576).toFixed(1)} MB`], ["Length", timeText(length())], !clip.own && ["Container", "MP4"]],
        ["Picture", !clip.own && ["Codec", "H.264"], ["Resolution", `${video.videoWidth} × ${video.videoHeight}`], ...(clip.own ? [] : [["Frames per second", "24"], ["HDR", "No"], ["Colour depth", "8 bits"]])],
        ...(clip.own ? [] : [["Sound", ["Codec", "AAC"], ["Channels", "Stereo"]]]),
        ...(clip.subtitles.length ? [["Subtitles", ["Format", "SRT"], ["Languages", clip.subtitles.map(({ name }) => name).join(", ")]]] : []),
      ].map(([name, ...lines]) => [name, ...lines.filter(Boolean)]);
      const text = groups.map(([name, ...lines]) => [name, ...lines.map((each) => each.join(": "))].join("\n")).join("\n\n");
      return [
        ...groups.map(([name, ...lines]) => el("dl", {}, el("dt", { text: name }), ...lines.map(([key, value]) => el("dd", {}, el("span", { text: key }), el("em", { text: value }))))),
        line(),
        row("copy", "Copy as text", "", () => navigator.clipboard.writeText(text).then(() => tell("The file details are in the clipboard"), () => tell("The browser didn't allow copying.", "warning"))),
      ];
    },
    subtitles: () => {
      const { clip } = state;
      const load = [
        row("open", "Load file…", "", () => { menu.close(); pickFile(); }),
        into("mic", "Create subtitles…", "", "create", "Writes down what is said in the video. This happens on your computer, and nothing is sent anywhere."),
      ];
      if (!clip.subtitles.length) return [note("This file has no subtitles"), ...load];
      return [
        choice("Off", "", !state.track, () => { state.track = null; report("subtitles"); }),
        ...clip.subtitles.map((track) => choice(track.name, "SRT", track === state.track, () => { state.track = track; report("subtitles"); })),
        ...load,
        line(),
        row("speech", "What did they say?", "H", () => { menu.close(); whatDidTheySay(); }, { tip: "Jumps back a few seconds and shows subtitles up to here. Again, it goes back further." }),
        stepperRow("delay", "Delay", Math.round(state.subDelay * 10), secondsText(state.subDelay), (value) => { state.subDelay = value / 10; }, "Shifts the subtitles when they don't match the speech. Plus shows them later, minus earlier."),
        sliderRow("size", "Size", [0.5, 2, 0.05], state.subSize, percent, (value) => { state.subSize = value; draw(); }, "Makes the subtitles larger or smaller, for example when you sit far from the screen."),
        sliderRow("position", "Position", [0, 100, 1], state.subPosition, (value) => (!value ? "Bottom" : value === 100 ? "Top" : `${value} % up`), (value) => { state.subPosition = value; draw(); }, "Moves the subtitles up, for example away from other text in the picture."),
        pretend("style", "Keep the file's own style", "ownStyle", "Shows the fonts and colours that come with the subtitles. Switched off, they look as chosen in the settings."),
      ];
    },
    create: () => [
      into("language", "Spoken language", chosen.spoken, "spoken", "Is recognised by itself. Choose it if that goes wrong, for example when the video begins in another language."),
      pretend("translate", "Translate into English", "translate", "Writes the subtitles in English, whatever is spoken. Other languages are not possible."),
      row("mic", "Start", "", needsApp("Creating subtitles is something")),
    ],
    spoken: choices("spoken", ["Automatic", ...LANGUAGES]),
    audio: () => [
      choice(state.clip.own ? "Track 1" : "English", state.clip.own ? "" : "Stereo, AAC", true, () => {}),
      line(),
      into("device", "Output", chosen.output, "output", "The speakers or headphones that play the sound. Other programs keep theirs."),
      into("channels", "Channels", state.channels, "channels", "How many speakers the sound is mixed for. Choose stereo if voices are missing or too quiet."),
      into("equalizer", "Equalizer", presetName(), "equalizer", "Makes low, middle or high sounds louder or quieter, for example to hear voices better."),
      stepperRow("delay", "Delay", Math.round(state.audioDelay * 10), secondsText(state.audioDelay), (value) => {
        if (value < 0) tell("Playing the sound earlier is something only the real Karfunkel can do.");
        state.audioDelay = clamp(value / 10, 0, 5);
        applySound();
      }, "Shifts the sound when it doesn't match the lips. Plus plays it later, minus earlier."),
      switchRow("loudness", "Even out loudness", state.even, (on) => { state.even = on; applySound(); }, "Raises quiet scenes and softens loud ones. Good for films at night."),
      switchRow("vol2", "Boost volume", state.boost, (on) => { state.boost = on; setVolume(on ? state.volume : Math.min(state.volume, 100)); }, "Lets the volume go up to 200 % for videos that are too quiet. Loud parts may distort."),
    ],
    output: choices("output", [["Default", "Follows Windows"]]),
    channels: () => [["Automatic", "Whatever the output device takes"], ["Stereo"], ["Mono", "The same on both ears"]].map(([name, detail]) => choice(name, detail, state.channels === name, () => { state.channels = name; applySound(); })),
    equalizer: () => {
      const presets = segmented("Presets", Object.keys(PRESETS), presetName(), (name) => { state.gains = [...PRESETS[name]]; applySound(); menu.refresh(); report("equalizer"); });
      const bands = BANDS.map((frequency, index) => {
        const name = frequency < 1000 ? String(frequency) : `${frequency / 1000}k`;
        const gain = el("span");
        const show = () => {
          gain.textContent = state.gains[index] > 0 ? `+${state.gains[index]}` : String(state.gains[index]).replace("-", "−");
          const [a, b] = [0.5, (state.gains[index] + 12) / 24].sort();
          input.style.setProperty("--a", a);
          input.style.setProperty("--f", b);
        };
        const input = el("input", { type: "range", min: "-12", max: "12", step: "1", "aria-label": `${name} hertz`, orient: "vertical", input: () => {
          state.gains[index] = Number(input.value);
          show();
          presets.querySelectorAll("button").forEach((each) => each.setAttribute("aria-pressed", String(each.textContent === presetName())));
          applySound();
        } });
        input.value = state.gains[index];
        show();
        return el("label", {}, gain, input, el("span", { text: name }));
      });
      return [presets, el("div", { class: "kf-bands" }, ...bands)];
    },
    picture: () => [
      into("upscaling", "Upscaling", chosen.upscaler === "Off" && (chosen.sharpen || chosen.chroma !== "Off") ? "On" : chosen.upscaler, "upscaling", "Enlarges small videos with better methods, so that they look sharper on a large screen. This takes a graphics card with some power."),
      into("motion", "Smooth motion", chosen.motion, "motion", "Adds frames between those of the video, so that movement looks more fluid."),
      into("colours", "Colours", state.colours.some(Boolean) ? "Changed" : "Original", "colours", "Brightness, contrast and colours of the picture, for videos that are too dark or too pale."),
      into("aspect", "Aspect ratio", state.aspect, "aspect", "The shape of the picture. Change it if people look stretched or squashed.", { lock: chosen.lock }),
      into("rotate", "Rotate", `${state.rotate}°`, "rotate", "Turns the picture, for example when a phone video lies on its side."),
      into("deinterlace", "Deinterlace", chosen.deinterlace, "deinterlace", "Removes the fine lines that old TV recordings and DVDs show when something moves."),
      into("hdr", "HDR", chosen.toneMapping, "hdr", "How HDR videos, which are brighter than others, are fitted to your screen."),
      switchRow("fill", "Zoom to fill", state.fill, (on) => { state.fill = on; applyPicture(); }, "Enlarges the picture until there are no black bars. This cuts off a little at the edges."),
      pretend("crop", "Crop black bars", "crop", "Cuts off black bars that are part of the video, so that films fill a wide screen or window. It looks at the whole video first, which takes a moment, and never cuts what a scene uses."),
      pretend("deband", "Smooth colour gradients", "deband", "Removes visible steps between similar colours, for example in the sky or in fog. Fine detail may get a little softer."),
    ],
    upscaling: () => [
      into("upscaling", "Detail", chosen.upscaler, "upscaler", "How the fine structures of the picture are enlarged. This makes the greatest difference."),
      into("colours", "Colour", chosen.chroma, "chroma", "Most videos store colours more coarsely than brightness. This gives coloured areas cleaner edges."),
      sliderRow("sharpen", "Sharpening", [0, 2, 0.1], chosen.sharpen, (value) => (value ? percent(value) : "Off"), (value) => choose("sharpen", value), "Makes edges crisper. Too much of it shows as bright outlines."),
    ],
    upscaler: choices("upscaler", [["Off", "Standard scaling (Lanczos)"], ["Bilinear", "Softest, easiest on the GPU"], ["EWA Lanczos sharp", "Smoother diagonal edges"], ["Anime4K fast", "For anime, mid-range GPUs"], ["Anime4K quality", "For anime, strong GPUs"],
      ["FSRCNNX 8", "Crisper live action"], ["FSRCNNX 16", "Finest detail, strong GPUs"], ["RAVU lite", "Sharp edges, light on the GPU"], ["RAVU zoom", "Sharp edges at any size"]]),
    chroma: choices("chroma", [["Off", "Standard colour scaling"], ["KrigBilateral", "Cleaner colour edges"]]),
    motion: choices("motion", [["Off", "The frames of the video"], ["Blend", "Mixes two frames, easy on the GPU"], ["RIFE fast", "New frames, mid-range GPUs"], ["RIFE balanced", "Fewer errors around edges"], ["RIFE quality", "Finest motion, strong GPUs"]]),
    colours: () => [
      ...COLOURS.map(([name, tip], index) => sliderRow("", name, [-100, 100, 1], state.colours[index], (value) => String(value).replace("-", "−"), (value) => { state.colours[index] = value; applyPicture(); report("colours"); }, tip, 0)),
      row("undo", "Reset", "", () => { state.colours = [0, 0, 0, 0, 0]; applyPicture(); menu.refresh(); }),
    ],
    aspect: () => [
      ...Object.keys(ASPECTS).map((name) => choice(name, "", state.aspect === name, () => { state.aspect = name; applyPicture(); })),
      line(),
      pretend("lock", "Lock window to it", "lock", "The window keeps the shape of the video when you resize it, so there are never black bars around it. Not while it is maximized, snapped or in fullscreen."),
    ],
    rotate: () => [0, 90, 180, 270].map((degrees) => choice(`${degrees}°`, "", state.rotate === degrees, () => { state.rotate = degrees; applyPicture(); })),
    deinterlace: choices("deinterlace", ["Off", ["Automatic", "Where the video says it is interlaced"], ["Always", "If you still see combs on movements"]]),
    hdr: () => [
      into("hdr", "Tone mapping", chosen.toneMapping, "toneMapping", "The method that brings very bright parts down to what your screen can show. Automatic suits most videos."),
      into("picture", "Screen peak", chosen.peak, "peak", "The greatest brightness of your screen in nits, for HDR videos that look too dark or too bright. Leave it on Automatic when HDR is off in Windows, as it changes normal videos as well."),
      note("How videos brighter than your screen are fitted to it"),
    ],
    toneMapping: choices("toneMapping", ["Automatic", ["Spline", "Even contrast, a good start"], ["BT.2390", "The standard for HDR on dimmer screens"], ["BT.2446a", "For well mastered films"], ["ST 2094-40", "Follows HDR10+ scene by scene"],
      ["Hable", "Keeps detail in lights and shadows"], ["Mobius", "Keeps colours true"], ["Reinhard", "Simple and bright"], ["Clip", "Cuts off what is too bright"]]),
    peak: choices("peak", ["Automatic", ...[100, 200, 300, 400, 600, 1000, 1500].map((nits) => `${nits} nits`)]),
  };
  const titles = {
    playlist: "Playlist", speed: "Playback speed", chapters: "Chapters", repeat: "Repeat", details: "File details", create: "Create subtitles", spoken: "Spoken language", output: "Output", channels: "Channels", equalizer: "Equalizer",
    upscaling: "Upscaling", upscaler: "Detail", chroma: "Colour", motion: "Smooth motion", colours: "Colours", aspect: "Aspect ratio", rotate: "Rotate", deinterlace: "Deinterlace", hdr: "HDR", toneMapping: "Tone mapping", peak: "Screen peak",
  };
  const pretend = (name, text, key, tip) => switchRow(name, text, chosen[key], (on) => choose(key, on), tip);
  const speedName = (speed) => (speed === 1 ? "Normal" : `${speed}×`);
  const presetName = () => Object.keys(PRESETS).find((name) => PRESETS[name].every((gain, index) => gain === state.gains[index])) ?? "Custom";
  function remove(clip) {
    const at = list.indexOf(clip);
    list.splice(at, 1);
    if (clip !== state.clip) return menu.refresh();
    if (!list.length) return close();
    openClip(list[at] ?? list[at - 1]);
    menu.refresh();
  }

  // ---------- windows in the window: the settings and the converter ----------
  const option = ({ name, tip, hint }, control, props) => {
    const more = typeof hint === "function" ? hint(chosen) : hint;
    return el(props ? (props.href ? "a" : "button") : "div", { class: "kf-option", "data-tip": tip, ...(props?.click && { type: "button" }), ...props }, el("span", {}, name, more && el("small", { text: more })), control);
  };
  const openLanguages = (each) => { sheet.choosing = each; sheet.refresh(true); };
  function control(each) {
    const { key, name } = each;
    const now = chosen[key];
    const set = (value) => { choose(key, value); sheet.refresh(); };
    if (each.of) return option(each, segmented(name, each.of.map((value) => [value, each.text?.(value) ?? String(value)]), now, set));
    if (each.colours) {
      return option(each, el("div", { class: "kf-dots", role: "group", "aria-label": name }, ...Object.entries(each.colours).map(([label, colour]) =>
        el("button", { type: "button", "aria-label": label, "aria-pressed": String(colour === now), style: `--dot:${colour}`, click: () => set(colour) }))));
    }
    if (each.range) {
      const shownValue = el("em", { text: each.text(now) });
      return option(each, el("div", { class: "kf-short" }, slider(name, each.range, now, (value) => { choose(key, value); shownValue.textContent = each.text(value); }), shownValue));
    }
    if (each.speaks) return option(each, el("em", {}, now || each.speaks, el("span", { html: icon("forward", 12) })), { click: () => openLanguages(each) });
    if (each.href) return option(each, el("em", {}, each.value, el("span", { html: icon(each.icon, 12) })), { href: each.href, target: "_blank", rel: "noopener" });
    if (!key) return option(each, el("em", { text: each.value }));
    return option(each, knob(), { click: () => set(!now), role: "switch", "aria-checked": String(now) });
  }
  // The second language only comes after a first one, and is never the same.
  function speak({ key }, language) {
    const other = key.endsWith("2") ? key.slice(0, -1) : `${key}2`;
    if (other.endsWith("2") && (!language || chosen[other] === language)) chosen[other] = "";
    choose(key, language);
    sheet.refresh();
  }
  function languages(each) {
    const first = each.after && chosen[each.after];
    const rows = ["", ...LANGUAGES.filter((name) => name !== first)].map((name) => {
      const node = choice(name || each.speaks, "", chosen[each.key] === name, () => speak(each, name));
      return node;
    });
    return [backRow(each.name, () => { sheet.choosing = null; sheet.refresh(true); }), ...rows];
  }
  const keyCaps = (keys) => el("span", { class: "kf-keys" }, ...keys.split(" then ").flatMap((chord, index) => [
    index ? el("em", { text: "then" }) : undefined, el("span", {}, ...chord.split(/\+(?=.)/).map((key) => el("kbd", { text: key }))),
  ]).filter(Boolean));
  const shortcutPage = () => [
    ...shortcuts.flatMap(([name, lines]) => [el("h3", { text: name }), el("div", { class: "kf-shortcuts" }, ...lines.map(([what, ...keys]) => el("div", {}, el("span", { text: what }), el("span", { class: "kf-chords" }, ...keys.map(keyCaps)))))]),
    note("An input.conf in the configuration folder changes these keys and adds others."),
  ];

  const sheets = {
    settings: { title: "Settings", body: () => {
      const page = settings[sheet.tab];
      const tabs = settings.map(({ name, icon: glyph }, index) => el("button", { type: "button", class: "kf-tab", role: "tab", "aria-selected": String(index === sheet.tab), "aria-label": name, click: () => { Object.assign(sheet, { tab: index, choosing: null }); sheet.refresh(true); } },
        el("span", { html: icon(glyph, 16) }), el("b", { text: name })));
      const options = sheet.choosing ? languages(sheet.choosing)
        : page.options ? [...page.options.filter(({ after }) => !after || chosen[after]).map(control), page.note && note(page.note)].filter(Boolean)
        : shortcutPage();
      return [el("div", { class: "kf-tabs", role: "tablist", "aria-orientation": "vertical" }, ...tabs), el("div", { class: "kf-options", role: "tabpanel", "aria-label": page.name }, ...options)];
    } },
    convert: { title: "Convert", body: () => {
      const encodes = !["Copy", "Remove"].includes(chosen.video);
      const hardware = encodes && chosen.video !== "VP9";
      const pick = (key) => (value) => {
        chosen[key] = value;
        const { video: pictures, sound: sounds } = CONTAINERS[chosen.format];
        if (!pictures.includes(chosen.video)) chosen.video = pictures[0];
        if (!sounds.includes(chosen.sound)) chosen.sound = sounds[0];
        sheet.refresh();
      };
      const field = (name, tip, key, values, works = true) => el("div", { class: `kf-field${works ? "" : " is-off"}`, "data-tip": tip }, el("span", { text: name }), segmented(name, values, chosen[key], pick(key)));
      const heights = [2160, 1440, 1080, 720, 480].filter((height) => height < video.videoHeight).map((height) => `${height}p`);
      const convert = needsApp("Converting videos is something");
      return [el("div", { class: "kf-form" },
        field("Format", "The kind of file. MP4 plays nearly everywhere, MKV can hold everything.", "format", Object.keys(CONTAINERS)),
        field("Video", "How the picture is stored. Copy keeps it as it is, which is fastest. H.265 and AV1 make smaller files than H.264, but old devices can't play them.", "video", CONTAINERS[chosen.format].video),
        field("Audio", "How the sound is stored. Copy keeps it as it is.", "sound", CONTAINERS[chosen.format].sound),
        field("Quality", "Better quality makes a larger file. With Balanced, a difference is hard to see.", "quality", ["Small", "Balanced", "High"], encodes || !["Copy", "Remove", "FLAC"].includes(chosen.sound)),
        field("Resolution", "Makes the picture smaller, which saves space.", "height", ["Original", ...heights], encodes),
        el("button", { type: "button", class: `kf-field${hardware ? "" : " is-off"}`, role: "switch", "aria-checked": String(hardware && chosen.hardware), "data-tip": "Converts much faster. The file gets a little larger for the same quality.", click: () => { if (hardware) pick("hardware")(!chosen.hardware); } }, el("span", { text: "Use the graphics card" }), knob()),
        el("div", { class: "kf-field kf-output" }, el("span", {}, `${state.clip.title}.${chosen.format.toLowerCase()}`, el("small", { text: "Videos" })), el("button", { type: "button", class: "kf-push", text: "Change…", click: convert })),
        el("button", { type: "button", class: "kf-push is-primary", text: "Convert", click: convert }))];
    } },
  };
  const sheet = {
    name: null, tab: 0, choosing: null,
    open(name, tab = 0) {
      hideCard();
      closeStrip();
      menu.close();
      Object.assign(this, { name, tab, choosing: null, from: document.activeElement });
      const closing = el("button", { type: "button", class: "kf-button", "aria-label": "Close", html: icon("close", 11), click: () => this.close() });
      this.body = el("div", { class: `kf-body is-${name}` });
      this.panel = el("section", { class: "kf-panel kf-sheet", role: "dialog", "aria-label": sheets[name].title }, el("header", {}, el("b", { text: sheets[name].title }), closing), this.body);
      backdrop.replaceChildren(this.panel);
      getComputedStyle(this.panel).opacity; // Without this, it would be there at once.
      backdrop.hidden = false;
      for (const part of [bar, start]) part.inert = true;
      this.refresh();
      closing.focus({ preventScroll: true });
      report(name);
    },
    close() {
      if (!this.name) return;
      hideExplanation();
      backdrop.hidden = true;
      for (const part of [bar, start]) part.inert = false;
      this.name = null;
      (root.contains(this.from) && this.from.checkVisibility?.() ? this.from : root).focus({ preventScroll: true });
    },
    // `fresh` is for another page, which begins at its top.
    refresh(fresh) {
      const items = () => [...this.body.querySelectorAll("button, input, a")];
      const [focused, top] = [items().indexOf(document.activeElement), this.page?.scrollTop ?? 0];
      const parts = sheets[this.name].body();
      const page = this.page = parts.at(-1);
      const rebuild = () => this.body.replaceChildren(...parts, scrollBar(page));
      if (fresh) rebuild(); else renew(this.body, rebuild);
      if (fresh && !calm.matches) page.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 150 });
      page.scrollTop = fresh ? 0 : top;
      const selected = this.body.querySelector('[aria-selected="true"]');
      if (focused >= 0) (fresh ? (this.choosing ? page.firstChild : selected) : items()[Math.min(focused, items().length - 1)])?.focus({ preventScroll: true });
    },
  };
  backdrop.addEventListener("keydown", (event) => {
    if (event.key === "Escape") { if (sheet.choosing) { sheet.choosing = null; sheet.refresh(true); } else sheet.close(); event.preventDefault(); }
    if (event.key === "Tab") {
      const items = [...backdrop.querySelectorAll("button, input, a")];
      const [edge, other] = event.shiftKey ? [items[0], items.at(-1)] : [items.at(-1), items[0]];
      if (event.target === edge) { other.focus(); event.preventDefault(); }
    }
    const by = { ArrowDown: 1, ArrowUp: -1 }[event.key];
    if (by && event.target.role === "tab") {
      const tab = clamp(sheet.tab + by, 0, settings.length - 1);
      Object.assign(sheet, { tab, choosing: null });
      sheet.refresh(true);
      event.preventDefault();
    }
    event.stopPropagation();
  });

  const backRow = (name, click) => el("div", { class: "kf-back" }, el("button", { type: "button", class: "kf-row", click }, mark("back", 12), el("b", { text: name })), line());
  // The app's thin scroll bar. It only shows where the page is.
  const scrollBar = (page) => {
    const bar = el("i", { class: "kf-scroll" });
    const show = () => {
      const { clientHeight, scrollHeight, scrollTop } = page;
      bar.hidden = scrollHeight <= clientHeight;
      bar.style.height = `${(clientHeight / scrollHeight) * (clientHeight - 8)}px`;
      bar.style.transform = `translateY(${(scrollTop / scrollHeight) * (clientHeight - 8)}px)`;
    };
    page.addEventListener("scroll", show, { passive: true });
    new ResizeObserver(show).observe(page);
    return bar;
  };

  const menu = {
    stack: [], page: null,
    open(page, anchor, point) {
      if (state.idle && page !== "main") return;
      hideCard();
      hideExplanation();
      const box = root.getBoundingClientRect();
      this.anchor?.setAttribute("aria-expanded", "false");
      Object.assign(this, { stack: [page], page, anchor });
      popover.hidden = false;
      anchor?.setAttribute("aria-expanded", "true");
      popover.style.maxHeight = "";
      this.fill(0, true);
      if (point) {
        const [x, y] = [clamp(point.clientX - box.left, 4, box.width - 284), clamp(point.clientY - box.top, 36, Math.max(box.height - popover.offsetHeight - 4, 36))];
        Object.assign(popover.style, { left: `${x}px`, top: `${y}px`, right: "auto", bottom: "auto" });
        popover.style.maxHeight = `${box.height - y - 4}px`;
      } else {
        const right = box.right - anchor.getBoundingClientRect().right;
        Object.assign(popover.style, { left: "auto", top: "auto", right: `${Math.max(right, 8)}px`, bottom: state.idle ? "44px" : "62px" });
      }
      popover.querySelector("button, input")?.focus({ preventScroll: true });
      report("menu");
    },
    push(page) { this.stack.push(page); this.page = page; this.fill(1); },
    back() { if (this.stack.length < 2) return this.close(true); this.stack.pop(); this.page = this.stack.at(-1); this.fill(-1); },
    close(refocus) {
      if (!this.page) return;
      popover.hidden = true;
      this.anchor?.setAttribute("aria-expanded", "false");
      if (refocus) (this.anchor ?? root).focus({ preventScroll: true });
      this.page = this.anchor = null;
    },
    refresh() {
      if (!this.page) return;
      const items = () => [...popover.querySelectorAll("button, input")];
      const [focused, top] = [items().indexOf(document.activeElement), this.body.scrollTop];
      renew(popover, () => this.fill());
      this.body.scrollTop = top;
      items()[Math.min(focused, items().length - 1)]?.focus({ preventScroll: true });
      draw();
    },
    fill(slide = 0, opens = false) {
      const before = popover.offsetHeight;
      const body = this.body = el("div", { class: "kf-page" }, ...pages[this.page]().filter(Boolean));
      const back = this.stack.length > 1 ? [backRow(titles[this.page], () => this.back())] : [];
      popover.replaceChildren(...back, el("div", { class: "kf-room" }, body, scrollBar(body)));
      if (slide) popover.querySelector("button, input")?.focus({ preventScroll: true });
      if (calm.matches || opens) return;
      if (slide) body.animate([{ opacity: 0, transform: `translateX(${slide * 16}px)` }, { opacity: 1, transform: "none" }], { duration: 150, easing: TURN });
      const after = popover.offsetHeight;
      if (after !== before) popover.animate([{ height: `${before}px` }, { height: `${after}px` }], { duration: 150, easing: EASE });
    },
  };
  popover.addEventListener("keydown", (event) => {
    const down = { ArrowDown: 1, ArrowUp: -1 }[event.key];
    if (down && event.target.type !== "range") {
      const items = [...popover.querySelectorAll("button, input")];
      items.at((items.indexOf(event.target) + down) % items.length).focus();
    } else if (event.key === "ArrowLeft" && event.target.type !== "range" && menu.stack.length > 1) menu.back();
    else if (event.key === "Escape") menu.back();
    else if (event.key !== "Tab") return event.stopPropagation();
    else return;
    event.preventDefault();
    event.stopPropagation();
  });

  // ---------- the window itself ----------
  function setMaximized(on) {
    root.classList.toggle("is-maximized", on);
    document.documentElement.classList.toggle("kf-covered", on);
    maximize.setAttribute("aria-label", on ? "Restore" : "Maximise");
    maximize.innerHTML = icon(on ? "restore" : "maximize", 10);
    applyPicture();
  }
  function setPinned(on) {
    root.classList.toggle("is-pinned", on);
    pin.setAttribute("aria-pressed", String(on));
    pin.innerHTML = icon(on ? "pinned" : "pin", 10);
    if (on) { tell("Scroll on. The window stays in the corner.", "pin"); report("pin"); }
    place();
  }
  function setMinimized(on) {
    setMaximized(false);
    root.classList.toggle("is-minimized", on);
    dock.hidden = !on;
    if (on) dock.focus({ preventScroll: true });
    else {
      if (!calm.matches) root.animate([{ opacity: 0, transform: "scale(.94)" }, { opacity: 1, transform: "none" }], { duration: 200, easing: EASE });
      root.focus({ preventScroll: true });
    }
  }
  function toggleFullscreen() {
    if (document.fullscreenElement) return document.exitFullscreen();
    // Phones of Apple only let the video itself fill the screen.
    if (root.requestFullscreen) root.requestFullscreen().catch(() => {});
    else video.webkitEnterFullscreen?.();
  }
  document.addEventListener("fullscreenchange", () => {
    const full = document.fullscreenElement === root;
    root.classList.toggle("is-fullscreen", full);
    fullscreen.innerHTML = icon(full ? "window" : "fullscreen");
    fullscreen.setAttribute("aria-label", full ? "Leave fullscreen" : "Fullscreen");
    applyPicture();
  });

  // Pinned, the window moves to the corner once its place is out of sight. Nobody needs a silent film they can't see, so it waits.
  let visible = true, waiting = false;
  function place() {
    root.classList.toggle("is-floating", root.classList.contains("is-pinned") && !visible && !document.fullscreenElement && !(chosen.pinWhilePlaying && video.paused));
    applyPicture();
    const seen = visible || root.classList.contains("is-floating");
    if (!seen && !video.paused && video.muted) { waiting = true; video.pause(); }
    else if (seen && waiting) { waiting = false; video.play().catch(() => {}); }
  }
  new IntersectionObserver(([entry]) => { visible = entry.isIntersecting; place(); }, { threshold: 0.15 }).observe(root.parentElement);
  // Windows in a window this small open over the page instead.
  const narrow = () => root.clientWidth < 560 || root.clientHeight < 300;
  new ResizeObserver(() => { root.classList.toggle("is-small", narrow()); root.style.setProperty("--kf-blur", `${24 / devicePixelRatio}px`); applyPicture(); if (!strip.hidden) drawStrip(); }).observe(root);

  // ---------- mouse, touch and keys ----------
  let clickTimer;
  screen.addEventListener("click", (event) => {
    if (menu.page) return menu.close();
    if (state.idle) return;
    if (clickTimer) { clearTimeout(clickTimer); clickTimer = null; return toggleFullscreen(); }
    clickTimer = setTimeout(() => { clickTimer = null; toggle(); }, 200);
  });
  root.addEventListener("contextmenu", (event) => {
    if (event.target.closest(".kf-popover, .kf-backdrop")) return;
    event.preventDefault();
    menu.open("main", null, event);
  });
  root.addEventListener("pointerenter", () => frames.warm());
  root.addEventListener("pointerdown", (event) => { if (menu.page && !event.target.closest(".kf-popover, .kf-screen") && !menu.anchor?.contains(event.target)) menu.close(); });
  // A click leaves the keys with the window, as in the app, and not with the button.
  root.addEventListener("mousedown", (event) => {
    if (!event.target.closest(".kf-controls button, .kf-title button, .kf-seek, .kf-strip, .kf-screen")) return;
    event.preventDefault();
    root.focus({ preventScroll: true });
  });
  document.addEventListener("pointerdown", (event) => { if (menu.page && !root.contains(event.target)) menu.close(); });
  // Focus that follows the mouse needs no frame around it; the first key brings it back.
  document.addEventListener("pointerdown", () => root.classList.add("by-mouse"), true);
  document.addEventListener("keydown", () => root.classList.remove("by-mouse"), true);
  root.addEventListener("dragover", (event) => { event.preventDefault(); root.classList.add("is-target"); });
  root.addEventListener("dragleave", () => root.classList.remove("is-target"));
  root.addEventListener("drop", (event) => {
    event.preventDefault();
    root.classList.remove("is-target");
    if (event.dataTransfer.files[0]) openFile(event.dataTransfer.files[0]);
  });

  const nextTrack = (by) => {
    const all = [null, ...state.clip.subtitles];
    state.track = all.at((all.indexOf(state.track ?? null) + by) % all.length);
    say(`Subtitles: ${state.track?.name ?? "Off"}`);
    report("subtitles");
  };
  let hiddenTrack = null;
  const keys = {
    " ": toggle, p: toggle, ArrowLeft: () => seekBy(-chosen.step), ArrowRight: () => seekBy(chosen.step), ArrowDown: () => seekBy(-60), ArrowUp: () => seekBy(60),
    "Shift+ArrowLeft": () => seekBy(-1), "Shift+ArrowRight": () => seekBy(1),
    ",": () => { video.pause(); seekBy(-1 / (state.clip.fps ?? 25), false); }, ".": () => { video.pause(); seekBy(1 / (state.clip.fps ?? 25), false); },
    PageDown: () => chapterBy(-1), PageUp: () => chapterBy(1), "<": () => step(-1), ">": () => step(1),
    9: () => { setVolume(state.volume - 2); say(`Volume: ${state.volume} %`); }, 0: () => { setVolume(state.volume + 2); say(`Volume: ${state.volume} %`); },
    m: () => { setMuted(!video.muted); say(`Mute: ${video.muted ? "yes" : "no"}`); },
    "[": () => setSpeed(video.playbackRate / 1.1), "]": () => setSpeed(video.playbackRate * 1.1), Backspace: () => setSpeed(1),
    j: () => nextTrack(1), J: () => nextTrack(-1), "#": () => say("Audio: English, the only track"),
    v: () => { [state.track, hiddenTrack] = state.track ? [null, state.track] : [hiddenTrack ?? state.clip.subtitles[0], null]; say(`Subtitles: ${state.track ? "shown" : "hidden"}`); },
    z: () => { state.subDelay = Math.round(state.subDelay * 10 - 1) / 10; say(`Subtitle delay: ${Math.round(state.subDelay * 1000)} ms`); },
    x: () => { state.subDelay = Math.round(state.subDelay * 10 + 1) / 10; say(`Subtitle delay: ${Math.round(state.subDelay * 1000)} ms`); },
    h: whatDidTheySay,
    l: () => {
      if (state.from === null) { state.from = video.currentTime; say(`Loop starts at ${timeText(state.from)}`); }
      else if (state.to === null) { state.to = video.currentTime; say(`Loop ends at ${timeText(state.to)}`); }
      else { state.from = state.to = null; say("Loop: off"); }
      drawChapters();
    },
    s: screenshot, f: toggleFullscreen, Enter: () => step(1), q: close,
    Escape: () => { if (sheet.name) sheet.close(); else if (!strip.hidden) closeStrip(true); else if (root.classList.contains("is-maximized")) setMaximized(false); else return false; },
    ContextMenu: () => menu.open("main", menuButtons.main), "Shift+F10": () => menu.open("main", menuButtons.main),
  };
  function press(key) {
    const action = keys[key];
    if (!action || ((state.idle || sheet.name) && key !== "Escape")) return false;
    return action() !== false;
  }
  root.addEventListener("keydown", (event) => {
    if (event.ctrlKey || event.altKey || event.metaKey || event.target.type === "range") return;
    if (event.target.closest("button") && (event.key === " " || event.key === "Enter")) return;
    const named = event.key.length > 1;
    [held, repeats] = [true, event.repeat];
    if (press(event.shiftKey && named ? `Shift+${event.key}` : event.key)) event.preventDefault();
  });

  for (const name of ["keyup", "blur"]) addEventListener(name, () => { held = repeats = false; });

  // ---------- what the video reports ----------
  video.addEventListener("loadedmetadata", () => { state.clip.seen = video.duration; drawChapters(); applyPicture(); draw(); });
  for (const name of ["play", "pause", "volumechange", "ratechange"]) video.addEventListener(name, draw);
  for (const name of ["play", "pause"]) video.addEventListener(name, () => { if (chosen.pinWhilePlaying) place(); });
  video.addEventListener("play", () => closeStrip());
  video.addEventListener("waiting", () => { buffering.hidden = video.seeking || video.readyState > 2; });
  for (const name of ["playing", "seeked", "canplay", "pause"]) video.addEventListener(name, () => { buffering.hidden = true; });
  video.addEventListener("error", () => { if (video.getAttribute("src")) tell(state.clip.own ? "Your browser can't play this file. The real Karfunkel plays almost everything." : "The film couldn't be loaded. Check your connection.", "warning"); });
  video.addEventListener("ended", () => {
    if (state.repeat === "File") { video.currentTime = 0; return video.play(); }
    if (list[list.indexOf(state.clip) + 1]) return step(1);
    draw();
  });
  setInterval(drawStats, 1000);
  (function tick() {
    if (!video.paused) {
      if (state.to !== null && state.from !== null && video.currentTime >= state.to) video.currentTime = state.from;
      draw();
    }
    if (held && arrow?.growing.currentTime > 300) arrow.growing.currentTime = 300;
    requestAnimationFrame(tick);
  })();

  // On a phone the window is small, so the film fills it.
  state.fill = matchMedia("(max-width: 640px)").matches;
  // The page begins at the picture of the poster.
  openClip(list[0], 10, false);
  if (!calm.matches) video.play().catch(() => {});

  return {
    root, video, press, state,
    sound: (on = video.muted) => { video.play().catch(() => {}); setMuted(!on); },
    voices: () => { state.gains = [...PRESETS.Voice]; applySound(); menu.open("audio", menuButtons.audio); menu.push("equalizer"); },
    film: (at = 0) => { if (state.clip !== list.find((clip) => clip.subtitles.length)) openClip(list.find((clip) => clip.subtitles.length), at); else if (state.idle) openClip(state.clip, at); },
    strip: openStrip,
    replay: whatDidTheySay,
    pin: () => setPinned(!root.classList.contains("is-pinned")),
    openFile: () => pickFile(),
    settings: (tab) => sheet.open("settings", tab),
    convert: () => sheet.open("convert"),
    page: (button, ...pages) => { menu.open(button, menuButtons[button]); for (const page of pages) menu.push(page); },
  };
}
