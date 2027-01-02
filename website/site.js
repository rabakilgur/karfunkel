import { mount } from "./player.js";
import { settings } from "./settings.js";

export const player = mount(document.querySelector("[data-player]"));
const { video, root } = player;
const calm = matchMedia("(prefers-reduced-motion: reduce)");

// ---------- things to try ----------
const toPlayer = () => root.parentElement.scrollIntoView({ behavior: calm.matches ? "auto" : "smooth", block: "center" });
const use = (track) => { player.state.track = player.state.clip.subtitles.find(({ name }) => name === track); };
const tries = {
  sound: () => player.sound(),
  // Without the usual subtitles, so that those for the repeated part stand out.
  replay: () => { player.film(); use(null); if (video.currentTime < 22) video.currentTime = 50; player.sound(true); player.replay(); },
  german: () => { player.film(); use("German"); if (video.currentTime < 11) video.currentTime = 39.5; },
  strip: () => player.strip(),
  voice: () => { player.sound(true); player.voices(); },
  pin: () => player.pin(),
  file: () => player.openFile(),
  settings: () => player.settings(),
  convert: () => player.convert(),
  upscaling: () => player.page("picture", "upscaling", "upscaler"),
  motion: () => player.page("picture", "motion"),
};
for (const link of document.querySelectorAll("[data-try]")) link.addEventListener("click", (event) => {
  event.preventDefault();
  toPlayer();
  tries[link.dataset.try]();
});
for (const button of document.querySelectorAll("[data-line]")) button.addEventListener("click", () => {
  toPlayer();
  player.film(39.5);
  use(button.dataset.line);
  video.currentTime = 39.5;
  video.play().catch(() => {});
});
const soundButton = document.querySelector('[data-try="sound"]');
video.addEventListener("volumechange", () => { soundButton.textContent = video.muted ? "Turn on the sound" : "Turn off the sound"; });

// The lights go down while a film plays with sound, and come back when the pointer leaves it. Only with a mouse: a phone would keep them down after a tap.
const mouse = matchMedia("(hover: hover)");
const dim = () => document.body.classList.toggle("is-dark", mouse.matches && !video.paused && !video.muted && root.matches(":hover"));
for (const name of ["play", "pause", "volumechange"]) video.addEventListener(name, dim);
root.addEventListener("pointerenter", dim);
root.addEventListener("pointerleave", dim);

// ---------- the picture to compare ----------
for (const box of document.querySelectorAll("[data-compare]")) {
  const input = box.querySelector("input");
  input.addEventListener("input", () => box.style.setProperty("--at", `${input.value}%`));
}

// ---------- the films that run by themselves ----------
// Only while they can be seen, and not for people who asked for less motion: they get the usual controls.
const motion = document.querySelector(".motion video");
const slow = document.querySelector("[data-slow]");
const machine = document.querySelector(".machine");
if (!calm.matches) {
  motion.controls = false;
  const watcher = new IntersectionObserver((seen) => {
    for (const { target, isIntersecting: visible } of seen) {
      if (target === machine) machine.classList.toggle("is-running", visible);
      else if (visible) motion.play().catch(() => { motion.controls = true; });
      else motion.pause();
    }
  });
  for (const film of [motion, machine]) watcher.observe(film);
}
slow.addEventListener("click", () => {
  const on = motion.playbackRate === 1;
  motion.playbackRate = on ? 0.25 : 1;
  slow.setAttribute("aria-pressed", String(on));
  slow.textContent = on ? "Watch it at full speed" : "Watch it slowed down";
  motion.play().catch(() => {});
});

// ---------- the film lights the room ----------
const light = document.querySelector(".light");
if (light) {
  const pen = light.getContext("2d");
  const [wide, high] = [light.width, light.height / 2];
  let last = 0;
  const glow = (now = 0) => {
    if (now - last > 80 && video.readyState >= 2 && !player.state.idle) {
      last = now;
      pen.globalAlpha = 0.35;
      pen.drawImage(video, 0, 0, wide, high);
      // The floor mirrors it.
      pen.save();
      pen.translate(0, high * 2);
      pen.scale(1, -1);
      pen.drawImage(video, 0, 0, wide, high);
      pen.restore();
    }
    requestAnimationFrame(glow);
  };
  glow();
  video.addEventListener("playing", () => document.body.classList.add("is-lit"), { once: true });
  video.addEventListener("loadeddata", () => document.body.classList.add("is-lit"), { once: true });
}

// ---------- the newest release, if GitHub answers ----------
fetch("https://api.github.com/repos/rabakilgur/karfunkel/releases/latest")
  .then((answer) => (answer.ok ? answer.json() : Promise.reject(answer.status)))
  .then(({ tag_name: tag, assets }) => {
    const setup = assets.find(({ name }) => name.endsWith("-setup.exe"));
    if (!setup) return;
    for (const link of document.querySelectorAll("[data-download]")) link.href = setup.browser_download_url;
    settings.at(-1).options[0].value = tag.replace(/^v/, "");
    const size = document.querySelector("[data-size]");
    size.textContent = `Version ${tag.replace(/^v/, "")}, ${Math.round(setup.size / 1e6)} MB. ${size.textContent}`;
  })
  .catch(() => { /* The links lead to the releases page then. */ });
