// Checks what the website would only show as a gap: icons without a path, files that aren't there, and the two functions that read times.
// Run it with: node scripts/check-website.mjs
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";

const site = new URL("../website/", import.meta.url);
const read = (name) => readFileSync(new URL(name, site), "utf8");
globalThis.matchMedia = () => ({ matches: false });
const { parseSrt, timeText } = await import(new URL("player.js", site));
const { icons } = await import(new URL("icons.js", site));
const { defaults, settings } = await import(new URL("settings.js", site));

assert.equal(timeText(5), "0:05");
assert.equal(timeText(59.96, true), "1:00.0");
assert.equal(timeText(3725), "1:02:05");
assert.deepEqual(parseSrt("\uFEFF1\r\n00:00:01,500 --> 00:00:03,000\r\n<i>Hi</i>\r\nyou\r\n\r\n2\r\nbroken\r\n"), [{ start: 1.5, end: 3, text: "Hi\nyou" }]);

const pages = ["index.html", "site.css", "site.js", "player.css", "player.js", "settings.js"].map(read).join("\n");
const files = new Set([...pages.matchAll(/["'(/]((?:media|fonts)\/[\w.-]+\.\w+|karfunkel\.svg)/g)].map(([, name]) => name));
for (const code of ["en", "de", "it", "pt", "es"]) files.add(`media/sprite-fright.${code}.srt`);
for (const name of files) assert.ok(existsSync(new URL(name, site)), `${name} is missing`);
for (const code of ["en", "de", "it", "pt", "es"]) assert.ok(parseSrt(read(`media/sprite-fright.${code}.srt`)).length > 5, `${code} has no lines`);

// The functions of the player that take the name of an icon first, and the message, which takes it last.
const player = read("player.js");
const named = [...player.matchAll(/\b(?:icon|mark|button|caption|row|into|switchRow|pretend|sliderRow|stepperRow|small)\("([\w-]+)"/g), ...player.matchAll(/\btell\(.*, "([\w-]+)"\)/g)];
assert.ok(named.length > 30);
for (const { icon, options = [] } of settings) {
  named.push([, icon], ...options.filter((option) => option.icon).map((option) => [, option.icon]));
  for (const { key, name } of options) assert.ok(!key || key in defaults, `the setting ${name} has no value to begin with`);
}
for (const [, name] of named) assert.ok(icons[name], `the icon ${name} is missing`);
console.log(`The website is complete: ${files.size} files, ${Object.keys(icons).length} icons.`);
