// Draws every logo file of pintu.
//
//   node brand/generate.mjs
//
// Pintu is Indonesian for door. The mark is one, a little open, next to a half circle. It fills a square.
// It has one color: black on white, or white on black.
// brand/pintu-icon.png and web/icon-180.png are pintu-icon-square.svg as a picture of 512 and 180 pixels, for Slack and phones.
// They can't show an svg, and round the corners themselves.

import { writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const r2 = (n) => Math.round(n * 100) / 100;
const BLACK = '#0A0A0B', WHITE = '#FFFFFF';

// ---- the mark, 60 x 60 -----------------------------------------------------
/** A shape with round corners. Every point is [x, y, how round]. */
function soft(...points) {
  const n = points.length;
  return points.map(([x, y, r], i) => {
    const toward = ([a, b]) => { const far = Math.hypot(a - x, b - y); return `${r2(x + (a - x) / far * r)} ${r2(y + (b - y) / far * r)}`; };
    return `${i ? 'L' : 'M'}${toward(points[(i + n - 1) % n])}Q${x} ${y} ${toward(points[(i + 1) % n])}`;
  }).join('') + 'Z';
}
const SIZE = 60;
const DOOR = soft([0, 0, 2.4], [21, 9, 3], [21, 60, 2.4], [0, 51, 3]);
const ROUND = 'M28 0H37A23 23 0 0 1 37 46H28A2 2 0 0 1 26 44V2A2 2 0 0 1 28 0Z';
const MARK = DOOR + ROUND;

// ---- the name, "pintu" in Plus Jakarta Sans Bold ----------------------------
// As outlines, 100 units to the em, so nobody needs the font. Its license, the SIL Open Font License, allows that.
const WORD = { x: 6.05, w: 230.05, d: 'M6.05 20L6.05 -54.35L18.43 -54.35L18.43 -43.55L17.15 -46.33Q19.98 -50.68 24.8 -53.11Q29.63 -55.55 35.85 -55.55Q43.6 -55.55 49.81 -51.79Q56.03 -48.03 59.66 -41.61Q63.3 -35.2 63.3 -27.18Q63.3 -19.25 59.7 -12.79Q56.1 -6.33 49.89 -2.56Q43.68 1.2 35.78 1.2Q29.85 1.2 24.9 -1.13Q19.95 -3.45 17.08 -7.9L19.18 -10.5L19.18 20ZM34.33 -10.8Q38.83 -10.8 42.29 -12.9Q45.75 -15 47.71 -18.71Q49.68 -22.43 49.68 -27.18Q49.68 -31.95 47.71 -35.61Q45.75 -39.28 42.29 -41.41Q38.83 -43.55 34.33 -43.55Q29.98 -43.55 26.53 -41.45Q23.08 -39.35 21.13 -35.64Q19.18 -31.93 19.18 -27.18Q19.18 -22.43 21.13 -18.71Q23.08 -15 26.53 -12.9Q29.98 -10.8 34.33 -10.8ZM70.7 0L70.7 -54.35L83.83 -54.35L83.83 0ZM70.7 -60.5L70.7 -74.5L83.83 -74.5L83.83 -60.5ZM93.43 0L93.43 -54.35L105.8 -54.35L105.8 -43.65L104.78 -45.55Q106.7 -50.53 111.03 -53.04Q115.35 -55.55 121.13 -55.55Q127.2 -55.55 131.82 -52.95Q136.45 -50.35 139.06 -45.73Q141.68 -41.1 141.68 -35L141.68 0L128.55 0L128.55 -31.9Q128.55 -35.53 127.18 -38.1Q125.8 -40.68 123.32 -42.11Q120.84 -43.55 117.61 -43.55Q114.38 -43.55 111.85 -42.11Q109.33 -40.68 107.94 -38.09Q106.55 -35.5 106.55 -31.9L106.55 0ZM175.03 0.6Q165.8 0.6 160.74 -4.46Q155.68 -9.53 155.68 -18.68L155.68 -42.73L146.3 -42.73L146.3 -54.35L147.3 -54.35Q151.3 -54.35 153.49 -56.49Q155.68 -58.63 155.68 -62.63L155.68 -66.75L168.8 -66.75L168.8 -54.35L181.35 -54.35L181.35 -42.73L168.8 -42.73L168.8 -19.43Q168.8 -16.65 169.75 -14.75Q170.7 -12.85 172.76 -11.88Q174.83 -10.9 177.98 -10.9Q178.7 -10.9 179.65 -11Q180.6 -11.1 181.55 -11.2L181.55 0Q180.13 0.23 178.33 0.41Q176.53 0.6 175.03 0.6ZM208.4 1.2Q202.05 1.2 197.41 -1.6Q192.78 -4.4 190.31 -9.41Q187.85 -14.43 187.85 -21.08L187.85 -54.35L200.98 -54.35L200.98 -22.2Q200.98 -18.8 202.35 -16.23Q203.73 -13.65 206.24 -12.23Q208.75 -10.8 211.95 -10.8Q215.23 -10.8 217.71 -12.24Q220.2 -13.68 221.59 -16.3Q222.98 -18.93 222.98 -22.45L222.98 -54.35L236.1 -54.35L236.1 0L223.73 0L223.73 -10.7L224.75 -8.8Q222.85 -3.83 218.51 -1.31Q214.18 1.2 208.4 1.2Z' };
const GAP = 19, SCALE = 0.6, LINE = 46; // the letters stand where the half circle ends
const WIDE = r2(SIZE + GAP + WORD.w * SCALE);
const NAME = WORD.d.replace(/(-?[\d.]+) (-?[\d.]+)/g, (_, x, y) => `${r2(SIZE + GAP + (x - WORD.x) * SCALE)} ${r2(LINE + y * SCALE)}`);

// ---- files -----------------------------------------------------------------
const out = (rel, s) => { writeFileSync(join(root, rel), s); console.log('wrote', rel, `${s.length}b`); };
const svg = (box, inner) => `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${box}">${inner}</svg>\n`;
/** A hair of space all around, or browsers shave off half a pixel where something round touches the edge. */
const around = (w, h) => `-0.6 -0.6 ${r2(w + 1.2)} ${r2(h + 1.2)}`;
const path = (color, d) => `<path fill="${color}" d="${d}"/>`;

out('brand/pintu-logo.svg', svg(around(WIDE, SIZE), path(BLACK, MARK + NAME)));
out('brand/pintu-logo-white.svg', svg(around(WIDE, SIZE), path(WHITE, MARK + NAME)));
out('brand/pintu-mark.svg', svg(around(SIZE, SIZE), path(BLACK, MARK)));
out('brand/pintu-mark-white.svg', svg(around(SIZE, SIZE), path(WHITE, MARK)));

// Browser tab and app icon: the mark on a black tile. `part` is how much of the tile it takes.
function icon(size, part, round = 0.24) {
  const k = r2(size * part / SIZE), at = r2((size - SIZE * k) / 2);
  return svg(`0 0 ${size} ${size}`, `<rect width="${size}" height="${size}" rx="${r2(size * round)}" fill="${BLACK}"/><path fill="${WHITE}" transform="translate(${at} ${at}) scale(${k})" d="${MARK}"/>`);
}
out('brand/pintu-icon.svg', icon(512, 0.54));
out('brand/pintu-icon-square.svg', icon(512, 0.54, 0));
out('web/favicon.svg', icon(64, 0.66));

// For the page, which draws it inline to pick up its color.
out('web/brand.js', `// Made by brand/generate.mjs.\nexport const LOGO = { box: '${around(WIDE, SIZE)}', path: '${MARK}${NAME}' };\n`);
