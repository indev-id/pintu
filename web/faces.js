// pintu: the faces that people have instead of a photo. All of them are drawn for pintu, from plain shapes that still work
// when they are small. The order is the one in src/server/faces.rs, because an address picks one by its number.

const INK = '#23242a', W = '#fff';
const c = (x, y, r, f) => `<circle cx="${x}" cy="${y}" r="${r}" fill="${f}"/>`;
const o = (x, y, rx, ry, f) => `<ellipse cx="${x}" cy="${y}" rx="${rx}" ry="${ry}" fill="${f}"/>`;
const p = (d, f) => `<path d="${d}" fill="${f}"/>`;
const r = (x, y, w, h, q, f) => `<rect x="${x}" y="${y}" width="${w}" height="${h}" rx="${q}" fill="${f}"/>`;
const l = (d, s = INK, w = 2.6) => `<path d="${d}" fill="none" stroke="${s}" stroke-width="${w}" stroke-linecap="round" stroke-linejoin="round"/>`;
const eye = (x, y, s = 3.4) => c(x, y, s, INK) + c(x + s * .35, y - s * .35, s * .32, W);
const eyes = (a, b, y, s) => eye(a, y, s) + eye(b, y, s);
/** White eyes that look somewhere. */
const look = (a, b, y, s, dx = 0, dy = 0) => [a, b].map((x) => c(x, y, s, W) + c(x + dx, y + dy, s * .55, INK)).join('');
/** Half closed, by a lid in the color of the head. */
const lids = (a, b, y, s, f) => [a, b].map((x) => p(`M${x - s - 1} ${y - s - 1}h${2 * s + 2}v${s + 1}h${-2 * s - 2}z`, f) + l(`M${x - s} ${y}h${2 * s}`, INK, 2)).join('');
const smile = (x, y, w = 6, d = 5, s = INK) => l(`M${x - w} ${y}q${w} ${d} ${2 * w} 0`, s);
const ears = (f, inner) => p('M12 30L15 8l17 11zM52 30L49 8 32 19z', f) + p('M17 22l1-8 8 6zM47 22l-1-8-8 6z', inner);
const cheeks = (a, b, y, f = '#ff9d9d') => c(a, y, 3.2, f) + c(b, y, 3.2, f);
const shades = (y) => p(`M10 ${y}h44v3q-1 9-10 9-8 0-9-9h-6q-1 9-9 9-9 0-10-9z`, INK) + l(`M15 ${y + 4}l4 4M40 ${y + 4}l4 4`, W, 1.8);

/** key: [name, color behind it, the drawing in 64 by 64] */
const FACES = {
  shiba: ['Such Shiba', '#7cc4f0', ears('#e39a45', '#7a4a1c') + c(32, 37, 21, '#e8a34e') + o(32, 46, 15, 12, '#fff3df') + o(21, 33, 5, 3.6, '#fff3df') + o(43, 33, 5, 3.6, '#fff3df') + look(23, 41, 35, 4.2, -1.8) + o(32, 42, 4, 3, INK) + l('M32 45v3M25 48q4 4 7 0q3 4 7 0')],
  grump: ['Cranky Cat', '#b7a6e8', ears('#cdbba7', '#e8a9a0') + c(32, 37, 21, '#e9ddcf') + o(22, 35, 9, 10, '#8f7560') + o(42, 35, 9, 10, '#8f7560') + look(22, 42, 37, 4.6, 0, 1) + l('M14 29l13 5M50 29l-13 5', INK, 3.2) + p('M29 42h6l-3 3.4z', '#c9786f') + l('M23 52q9-8 18 0')],
  shades: ['Shades Cat', '#ffd35c', ears('#4a4f5c', '#f2a6b3') + c(32, 37, 21, '#5b6170') + shades(28) + p('M29 43h6l-3 3.4z', '#f2a6b3') + l('M24 49q8 6 15-1', W)],
  goose: ['Chaos Goose', '#7ecb8f', p('M20 64q-2-14 6-22l14 0q8 8 6 22z', W) + c(32, 28, 16, W) + p('M22 32q10-6 20 0l-3 9q-7 5-14 0z', '#f58a2c') + l('M23 36q9 4 18 0', '#a9520f', 2) + eyes(24, 40, 24, 3) + l('M18 17l9 4M46 17l-9 4', INK, 3)],
  raccoon: ['Trash Panda', '#a8d468', c(15, 19, 8, '#6d7480') + c(49, 19, 8, '#6d7480') + c(15, 19, 4, INK) + c(49, 19, 4, INK) + c(32, 37, 21, '#9aa2af') + p('M32 26q-14-3-21 9 5 14 17 8zM32 26q14-3 21 9-5 14-17 8z', '#3a3f4b') + o(32, 47, 10, 8, '#eef0f4') + look(23, 41, 36, 4.2, 1.2, 1) + o(32, 43, 4, 3, INK) + smile(32, 48, 5, 4)],
  fine: ['Totally Fine', '#5b3a5e', p('M32 4q4 12 14 18 10 10 8 22-3 18-22 18T10 44q-2-10 6-18 2 5 5 5-1-15 11-27z', '#ff7a2f') + p('M32 26q12 9 12 20 0 14-12 14T20 46q0-11 12-20z', '#ffd15c') + eyes(27, 37, 45, 2.8) + smile(32, 51, 5, 5)],
  duck: ['Rubber Duck', '#58b6e8', c(32, 34, 22, '#ffd43b') + p('M28 13q3-9 9-6-2 3 1 6z', '#ffd43b') + eyes(22, 42, 30, 3.8) + p('M19 42q13-9 26 0-4 10-13 10t-13-10z', '#ff8a2b') + l('M20 42q12 4 24 0', '#b9560e', 2)],
  capybara: ['Chill Capybara', '#8ed6c4', c(16, 20, 5.5, '#8a5a35') + c(48, 20, 5.5, '#8a5a35') + r(12, 17, 40, 42, 18, '#b57b4b') + r(20, 38, 24, 21, 10, '#9a6338') + look(20, 44, 32, 4) + lids(20, 44, 32, 4, '#b57b4b') + o(28, 43, 2, 2.6, INK) + o(36, 43, 2, 2.6, INK) + l('M27 52h10') + c(32, 11, 6.5, '#ff9f2e') + p('M32 6q4-5 8-3-2 5-8 3z', '#4fae4f')],
  frog: ['Monday Frog', '#f7c6d9', c(19, 21, 11, '#5fb556') + c(45, 21, 11, '#5fb556') + o(32, 40, 24, 18, '#5fb556') + look(19, 45, 21, 7) + lids(19, 45, 21, 7, '#5fb556') + l('M17 45q15-7 30 0', '#2c6b2a', 3) + c(28, 35, 1.2, '#2c6b2a') + c(36, 35, 1.2, '#2c6b2a')],
  sloth: ['No Rush', '#9fcf7c', c(32, 34, 23, '#94765a') + o(32, 37, 18, 15, '#ecd9bd') + p('M15 36q3-9 13-5-1 8-13 5zM49 36q-3-9-13-5 1 8 13 5z', '#6a4d36') + l('M20 35h6M38 35h6', W, 2.4) + o(32, 40, 4.4, 3.2, INK) + smile(32, 45, 8, 6)],
  rainbow: ['Rainbow Toast', '#23356e', [['#ff5a5a', 20], ['#ffb03b', 25], ['#ffe94d', 30], ['#58d66b', 35], ['#4aa8ff', 40], ['#a368ff', 45]].map(([f, y]) => r(0, y, 24, 5, 0, f)).join('') + p('M20 24q0-9 9-9h20q9 0 9 9 0 4-3 6v19q0 4-4 4H27q-4 0-4-4V30q-3-2-3-6z', '#c98a4b') + r(27, 21, 24, 27, 5, '#ff9ed2') + eyes(33, 45, 32, 2.8) + smile(39, 38, 4, 4) + c(31, 25, 1.4, '#e0428f') + c(47, 44, 1.4, '#e0428f') + c(42, 25, 1.4, '#e0428f')],
  llama: ['Drama Llama', '#ff9e8a', p('M20 22L18 5l9 12zM44 22l2-17-9 12z', '#f0e2cc') + r(20, 15, 24, 49, 11, '#fbf2e2') + c(25, 16, 5, W) + c(32, 13, 6, W) + c(39, 16, 5, W) + eyes(25, 39, 29, 2.8) + l('M21 25l6-1M43 25l-6-1') + o(32, 41, 8.5, 7, '#ecd6b6') + c(29.5, 39, 1.2, INK) + c(34.5, 39, 1.2, INK) + l('M28 45q4-3 8 0', INK, 2.2)],
  penguin: ['Awkward Penguin', '#6fd0dd', o(32, 38, 22, 26, '#2d3547') + p('M32 26q-6-9-13-4-6 8-1 20 5 14 14 14t14-14q5-12-1-20-7-5-13 4z', W) + look(25, 39, 31, 4.4, 2, 1) + p('M27 38h10l-5 6z', '#ffa52e') + cheeks(20, 44, 42)],
  seal: ['Awkward Seal', '#4c8fc9', p('M10 64q-2-46 22-46t22 46z', '#b9c4d0') + eyes(22, 42, 35, 4.6) + o(27, 46, 6, 5, '#dde4eb') + o(37, 46, 6, 5, '#dde4eb') + o(32, 42, 4, 2.8, INK) + l('M12 44l8 1M12 50l8-1M52 44l-8 1M52 50l-8-1', '#7d8894', 1.6) + l('M28 54h8')],
  otter: ['Business Otter', '#e9c46a', c(15, 24, 5, '#6b4a33') + c(49, 24, 5, '#6b4a33') + o(32, 32, 20, 18, '#8a6245') + o(32, 38, 12, 9, '#e9d4b9') + eyes(23, 41, 28, 3) + o(32, 34, 4.4, 3, INK) + smile(32, 39, 5, 4) + p('M14 64q2-14 18-14t18 14z', '#2f3e5e') + p('M25 51l7 7 7-7v13H25z', W) + p('M30 55h4l2 9h-8z', '#d6453d')],
  monkey: ['Side-eye Monkey', '#8fd19e', c(10, 34, 8, '#8c5a3a') + c(54, 34, 8, '#8c5a3a') + c(10, 34, 4, '#e8b48a') + c(54, 34, 4, '#e8b48a') + c(32, 32, 22, '#8c5a3a') + p('M32 22q-6-6-12-1-6 7 1 14-4 16 11 17 15-1 11-17 7-7 1-14-6-5-12 1z', '#f0c299') + look(25, 39, 29, 4.6, 2.6, .4) + c(30, 38, 1, INK) + c(34, 38, 1, INK) + l('M26 45h12')],
  chick: ['Success Chick', '#ef7b5e', c(32, 34, 21, '#ffe066') + l('M32 13V7M32 13l-6-5M32 13l6-5', '#f5b82e', 3) + eyes(24, 40, 32, 3.2) + l('M19 25l8 3M45 25l-8 3', INK, 2.8) + p('M27 38h10l-5 6z', '#ff8a2b') + p('M42 48q0-6 5-6h7q4 0 4 5v6q0 6-7 6h-3q-6 0-6-6z', '#ffd02e') + l('M48 47h9M48 51h9', '#d99a10', 1.8)],
  owl: ['Really? Owl', '#6c7fd8', p('M12 14l14 6h12l14-6-2 24q-3 22-18 22T14 38z', '#a9784d') + look(22, 42, 30, 9.5, 0) + p('M11 21l19 6-1-6-14-7zM53 21l-19 6 1-6 14-7z', '#7d5230') + p('M28 35h8l-4 8z', '#ffb02e') + l('M24 49l3 3 3-3M34 49l3 3 3-3', '#7d5230', 2.2)],
  hamster: ['Dramatic Hamster', '#d94f6b', c(17, 19, 7, '#d9924a') + c(47, 19, 7, '#d9924a') + c(32, 37, 22, '#edaa60') + p('M32 24q6 0 6 9h14q0 25-20 25T12 33h14q0-9 6-9z', '#fff4e3') + eyes(22, 42, 34, 5) + l('M16 25l8-2M48 25l-8-2') + o(32, 42, 2.8, 2, '#e07b7b') + o(32, 50, 4, 5, '#8c2f3c')],
  unicorn: ['Office Unicorn', '#8f7bea', p('M32 2l5 17H27z', '#ffd34d') + l('M29.5 12l5-1M28.5 16l7-1.5', '#d99a10', 1.6) + p('M17 24l1-11 9 7zM47 24l-1-11-9 7z', W) + r(16, 17, 32, 41, 15, W) + p('M16 40q-7-18 5-24 6-3 11 1-9 3-9 10-1 8-7 13z', '#ff7fc0') + p('M14 46q-5-9 2-16 1 9 4 11z', '#5ad1e6') + eyes(27, 41, 34, 3) + r(22, 43, 20, 15, 7.5, '#ffd9ec') + c(28, 49, 1.3, INK) + c(36, 49, 1.3, INK) + smile(32, 53, 4, 3)],
  dino: ['Clever Dino', '#f3b562', p('M12 30Q12 9 32 9t21 19v13q0 7-7 7H33l-2 16H15z', '#57a773') + c(24, 24, 6, W) + c(25.5, 24, 3, INK) + l('M17 16l11 0', '#2f6b47', 3) + c(48, 25, 1.6, '#2f6b47') + l('M30 39h21', '#2f6b47', 2.6) + p('M35 39l2.5 5 2.5-5zM42 39l2.5 5 2.5-5z', W) + p('M34 64q-3-9 6-11 6 0 5 6l-3 5z', '#7cc797')],
  bear: ['Bear With Me', '#76b5a0', c(15, 18, 8, '#7b4f32') + c(49, 18, 8, '#7b4f32') + c(15, 18, 4, '#c08a5f') + c(49, 18, 4, '#c08a5f') + c(32, 36, 22, '#94623f') + o(32, 44, 11, 9, '#e2bd95') + eyes(23, 41, 32, 3) + l('M19 25l7-2M45 25l-7-2') + o(32, 40, 4.4, 3, INK) + l('M28 48q4-3 8 0')],
  pug: ['Side-eye Pug', '#e39bc1', p('M11 34Q8 14 20 14l5 9zM53 34q3-20-9-20l-5 9z', '#3b3338') + c(32, 37, 21, '#dcb98a') + o(32, 44, 14, 12, '#4a3f43') + look(21, 43, 34, 6, -2.8, .5) + l('M27 23q5 3 10 0M28 27q4 2 8 0', '#ab8653', 2) + o(32, 39, 4.4, 3, INK) + l('M24 49q4-4 8-2 4-2 8 2', '#16131a')],
  husky: ['Loud Husky', '#4fa3a5', ears('#56606f', '#d8a7a7') + c(32, 37, 21, '#66717f') + p('M32 26q-9-7-15 1-3 9 3 15 0 16 12 16t12-16q6-6 3-15-6-8-15-1z', W) + [23, 41].map((x) => c(x, 34, 4.2, '#7fd0ff') + c(x, 34, 2, INK)).join('') + o(32, 40, 3.8, 2.6, INK) + p('M25 45h14q0 11-7 11t-7-11z', '#8c2f3c') + o(32, 53, 4, 2.6, '#ff8f9d')],
  longcat: ['Long Cat', '#ff8f70', p('M19 19l3-15 10 8 10-8 3 15z', W) + r(19, 11, 26, 60, 13, W) + eyes(27, 37, 23, 2.6) + p('M30.4 27h3.2l-1.6 2z', '#f19aa9') + l('M29 31q1.5 1.5 3 0 1.5 1.5 3 0', INK, 1.8) + l('M19 40H7M45 40h12', W, 7) + l('M26 40v.1M38 40v.1', '#ddd8d4', 2)],
  loaf: ['Cat Loaf', '#6b8fd6', p('M8 58V40q0-15 24-15t24 15v18z', '#d08a45') + p('M8 58V40q0-9 8-12-3 16 0 30zM56 58V40q0-9-8-12 3 16 0 30z', '#b06f2e') + p('M17 34l1-15 10 7h8l10-7 1 15q0 12-15 12T17 34z', '#eba85e') + l('M32 25v6M27 26v4M37 26v4', '#b06f2e', 2) + l('M22 36q2.5-3 5 0M37 36q2.5-3 5 0') + p('M30 38h4l-2 2.4z', '#d76f6f')],
  potato: ['Couch Potato', '#5fae8b', p('M14 40q-4-22 14-29 20-5 24 16 3 20-6 28-9 6-20 3-10-4-12-18z', '#cfa06a') + c(20, 26, 1.6, '#a97b45') + c(45, 21, 1.8, '#a97b45') + c(44, 50, 1.8, '#a97b45') + c(23, 49, 1.4, '#a97b45') + look(26, 40, 32, 4.6) + lids(26, 40, 32, 4.6, '#cfa06a') + smile(33, 41, 6, 4)],
  avocado: ['Guac Star', '#f2d06b', p('M32 5q10 0 12 14 9 9 8 21-2 20-20 20T12 40q-1-12 8-21Q22 5 32 5z', '#4f7d3a') + p('M32 10q7 0 8.5 12 7 8 7 17-1.5 16-15.5 16T16.5 39q0-9 7-17Q25 10 32 10z', '#d9e88a') + eyes(27, 37, 24, 2.6) + smile(32, 28, 4, 4) + c(32, 43, 8.5, '#8a5a35') + c(29, 40, 2.4, '#b17d52')],
  taco: ['Taco Tuesday', '#4b86c2', c(17, 27, 7, '#6cc04a') + c(27, 20, 7, '#e5533d') + c(38, 20, 7, '#6cc04a') + c(47, 27, 7, '#e5533d') + p('M6 48Q8 22 32 22t26 26q0 5-5 5H11q-5 0-5-5z', '#f4b942') + c(15, 45, 1.4, '#cf8f1c') + c(48, 41, 1.4, '#cf8f1c') + c(40, 30, 1.4, '#cf8f1c') + eyes(25, 39, 39, 3.2) + smile(32, 44, 5, 5)],
  pizza: ['Last Slice', '#6ab187', p('M8 17q24-12 48 0L32 62z', '#ffcf5c') + p('M5 17q27-15 54 0l-3 7Q32 11 8 24z', '#cf8440') + c(22, 27, 4.4, '#d9482f') + c(43, 28, 4.4, '#d9482f') + c(33, 50, 3.4, '#d9482f') + eyes(27, 38, 35, 2.6) + l('M29 42q4-3 7 0', INK, 2.2)],
  banana: ['Dancing Banana', '#8d6bd1', p('M41 5l6 2q2 5-1 9 8 30-22 44-9 3-13-3 17-6 20-24 1-10 7-18z', '#ffdf4d') + p('M41 5l6 2-1 6-6-1z', '#8a6420') + p('M11 57q4 6 13 3l-3-5q-5 3-10 2z', '#8a6420') + eyes(33, 42, 28, 2.6) + smile(36, 34, 4, 5) + l('M27 40l-13-7M46 38l11-7', INK, 2.6)],
  pickle: ['Big Dill', '#ffb37a', r(18, 5, 28, 56, 14, '#5b9a3c') + [[24, 14], [39, 12], [23, 48], [40, 50], [32, 55], [42, 24], [21, 27]].map(([x, y]) => c(x, y, 1.6, '#3f7327')).join('') + shades(25) + smile(32, 42, 6, 5)],
  egg: ['Famous Egg', '#5ec2c0', p('M32 6q19 13 19 33 0 20-19 20T13 39Q13 19 32 6z', '#f3cfa8') + o(24, 24, 4, 7, '#fbe5cc') + eyes(25, 39, 38, 3) + cheeks(19, 45, 44, '#f2a07f') + smile(32, 43, 4, 4)],
  cactus: ['Free Hugs', '#f5a66b', l('M12 25v9q0 6 8 6M52 21v9q0 6-8 6', '#3f9a5f', 9) + r(20, 8, 24, 50, 12, '#4bb071') + l('M26 15v5M38 13v5M26 48v5M38 47v5M32 11v3', '#2f7a4a', 2) + eyes(27, 37, 30, 2.8) + cheeks(24, 40, 36) + smile(32, 35, 4, 4) + c(41, 9, 4.4, '#ff6fa0') + c(41, 9, 1.6, '#ffe066')],
  ghost: ['Ghosted You', '#5a5f8f', p('M12 58V31q0-22 20-22t20 22v27l-7-6-6 6-7-6-7 6-6-6z', '#f4f5ff') + o(25, 30, 3.4, 4.6, INK) + o(39, 30, 3.4, 4.6, INK) + o(32, 41, 3.4, 4.4, INK) + cheeks(19, 45, 38, '#ffc3d3')],
  robot: ['Beep Boop', '#f08a8a', l('M32 15V8', '#8795a8', 3) + c(32, 7, 4, '#ffd34d') + r(6, 28, 6, 14, 3, '#8795a8') + r(52, 28, 6, 14, 3, '#8795a8') + r(11, 15, 42, 40, 9, '#c3cedb') + r(16, 22, 32, 16, 8, '#26344a') + c(25, 30, 4, '#5df2d6') + c(39, 30, 4, '#5df2d6') + r(22, 43, 20, 6, 2, '#26344a') + l('M27 43v6M32 43v6M37 43v6', '#c3cedb', 1.4)],
  alien: ['Not From Here', '#3d2f66', p('M32 7q23 0 22 20-1 17-22 33Q11 44 10 27 9 7 32 7z', '#8fe36b') + p('M14 28q13-2 15 12-14 1-15-12zM50 28q-13-2-15 12 14 1 15-12z', '#181a24') + c(19, 32, 1.6, W) + c(41, 34, 1.6, W) + smile(32, 48, 4, 3)],
  skeleton: ['Still Waiting', '#4f7f8f', p('M10 30Q10 8 32 8t22 22q0 9-7 13v9q0 5-5 5H22q-5 0-5-5v-9q-7-4-7-13z', '#f3efe4') + c(23, 31, 6.4, INK) + c(41, 31, 6.4, INK) + c(24, 32, 1.8, W) + c(42, 32, 1.8, W) + p('M32 37l3 6h-6z', INK) + l('M25 49v7M32 49v7M39 49v7', '#a59d88', 2)],
  wizard: ['It\u2019s Magic', '#38a3a5', p('M17 38q-3 26 15 26t15-26z', '#eceff5') + c(32, 34, 14, '#f3c9a5') + p('M32 0l17 27q-17 6-34 0z', '#5a4fcf') + p('M7 27q25-8 50 0 0 5-3 6-22-7-44 0-3-1-3-6z', '#4a3fb5') + p('M31 11l1.5 3.5 3.5.5-2.7 2.5.8 3.5-3.1-1.8-3.1 1.8.8-3.500L26 15l3.5-.5z', '#ffd34d') + eyes(26, 38, 36, 2.6) + p('M22 43q5-4 10 0 5-4 10 0-4 5-10 2-6 3-10-2z', W)],
  ninja: ['Ninja Dev', '#e8d3a2', l('M50 22l10-6M50 24l11 2', '#d6453d', 4) + c(32, 34, 23, '#2c3040') + r(12, 26, 40, 14, 7, '#f0c299') + eyes(24, 40, 33, 3) + l('M18 27l9 3M46 27l-9 3', INK, 2.6) + p('M10 24q22-9 44 0l-1-5Q32 9 11 19z', '#d6453d')],
  parrot: ['Party Parrot', '#ff77b8', p('M14 64q-6-52 20-54 22 0 19 24-1 8-5 12l4 18z', '#4fd17a') + p('M34 10q-8-8-13-4 5 1 5 7z', '#ffd34d') + c(33, 28, 6, W) + c(34, 28, 3.2, INK) + p('M41 27q13-4 14 8-1 8-6 11-7-5-8-19z', '#5b5f70') + l('M20 48q5 7 13 3', '#2f9a55', 2.6)],
  floppy: ['Save Icon', '#ffc857', p('M10 13q0-4 4-4h32l9 9v33q0 4-4 4H14q-4 0-4-4z', '#3f6fd1') + r(20, 9, 22, 13, 2, '#d5deec') + r(34, 11, 5, 9, 1, '#3f6fd1') + r(16, 29, 33, 22, 3, W) + eyes(26, 39, 37, 2.8) + smile(32.5, 42, 5, 4)],
  bug: ['It\u2019s a Feature', '#bfe3a0', l('M10 28l-6-4M9 40H3M12 50l-6 5M54 28l6-4M55 40h6M52 50l6 5', INK, 2.8) + l('M25 13q-2-7-8-7M39 13q2-7 8-7', INK, 2.4) + c(32, 38, 21, '#e5483d') + p('M13 29Q17 11 32 11t19 18q-19 8-38 0z', INK) + l('M32 33v25', INK, 2.4) + c(22, 43, 3.6, INK) + c(42, 43, 3.6, INK) + c(26, 52, 2.4, INK) + c(38, 52, 2.4, INK) + look(25, 39, 23, 4.4, 1)],
  cloud: ['Works in the Cloud', '#4f86e0', c(20, 38, 13, W) + c(44, 38, 13, W) + c(32, 28, 15, W) + r(12, 34, 40, 17, 8.5, W) + eyes(26, 38, 35, 3) + cheeks(21, 43, 41, '#ffc3d3') + smile(32, 40, 4, 4)],
  coffee: ['But First, Coffee', '#d98e5f', l('M24 15q-4-4 0-8M33 15q-4-4 0-8M42 15q-4-4 0-8', '#fff1df', 2.6) + l('M48 30q10-1 10 8t-12 9', W, 5) + p('M12 21h38v22q0 14-14 14H26q-14 0-14-14z', W) + p('M12 21h38v5H12z', '#6b4128') + look(24, 38, 36, 4.6, 0, 0) + smile(31, 45, 5, 5)],
  troll: ['Bridge Troll', '#7a6fb0', p('M13 31L1 23l5 16 9 4zM51 31l12-8-5 16-9 4z', '#6f9f63') + o(32, 38, 21, 22, '#82b574') + p('M24 18Q22 4 32 1q10 3 8 17z', '#ff7a45') + look(24, 40, 32, 4.4, 1, 1) + l('M18 25l10 3M46 25l-10 3', '#3f6635', 3) + o(32, 40, 5, 4, '#5f8f54') + l('M21 48q11 8 22 0', '#2f4d28', 2.8) + p('M26 50l2-5 2 6zM38 50l-2-5-2 6z', W)],
  moon: ['To the Moon', '#1f2c56', c(12, 14, 1.4, W) + c(54, 12, 1.6, W) + c(53, 52, 1.4, W) + c(9, 50, 1.2, W) + c(32, 34, 21, '#ffe08a') + c(20, 24, 3.6, '#edc45c') + c(45, 45, 4, '#edc45c') + c(24, 49, 2.6, '#edc45c') + eyes(27, 41, 33, 3) + smile(34, 39, 5, 5) + p('M49 5q6 3 5 11l-5 6-6-5 0-6z', '#e5533d') + c(49.5, 12, 2, W)],
  cone: ['Under Construction', '#5c6b80', r(6, 52, 52, 8, 3, '#c9501a') + p('M27 6h10l13 46H14z', '#ff7b2e') + p('M23.2 20h17.600l3 10H20.300z', W) + p('M17 41h30l3 11H14z', W) + eyes(27, 37, 35.5, 2.6) + l('M29 39.500h6', INK, 2)],
  blob: ['Thinking Blob', '#6fa8dc', p('M9 52Q7 11 32 11t23 41q0 6-6 6H15q-6 0-6-6z', '#ffd34d') + look(24, 40, 29, 4.4, 1.6, -2) + l('M19 22q4-4 9-1M37 19q5-1 8 3') + l('M27 40q5-3 9 0') + p('M20 51q-1-6 6-6h12q3 0 3 3t-3 3h-6q2 9-6 9-6-1-6-9z', '#f0a63c')],
  octopus: ['Multitasker', '#ffd9a0', l('M15 42q-1 14-10 13M23 46q0 12-6 15M32 47v15M41 46q0 12 6 15M49 42q1 14 10 13', '#d95f8c', 6.5) + p('M10 30Q10 7 32 7t22 23q0 19-22 19T10 30z', '#ee7ba6') + eyes(24, 40, 30, 4) + cheeks(17, 47, 37, '#ffb3cd') + smile(32, 37, 4, 4) + c(41, 14, 2.6, '#f7a6c5') + c(47, 20, 1.8, '#f7a6c5')],
};

export const faceKeys = Object.keys(FACES);
export const faceName = (key) => FACES[key]?.[0] || '';
/** Who chose which, by the number of the person. The server says it together with who is here. */
let chosen = {};
export const knowFaces = (map) => { chosen = map || {}; };
/** The one that goes with an address. The same sum as in src/server/faces.rs. */
const ofAddress = (email) => faceKeys[new TextEncoder().encode(email).reduce((h, b) => Math.imul(h ^ b, 0x01000193) >>> 0, 0x811c9dc5) % faceKeys.length];
/** For someone who is here, by number, or for an address that was only invited. */
export const faceOf = (id) => chosen[id] || (typeof id === 'string' ? ofAddress(id) : faceKeys[id % faceKeys.length]);

/** Each drawing is in the page once, and used as often as people show up. Outside of the body, which is written anew at times. */
function drawFaces() {
  if (document.getElementById('faces')) return;
  const all = faceKeys.map((k) => `<symbol id="face-${k}" viewBox="0 0 64 64"><path d="M0 0h64v64H0z" fill="${FACES[k][1]}"/>${FACES[k][2]}</symbol>`).join('');
  const box = document.createElement('template');
  box.innerHTML = `<svg id="faces" width="0" height="0" aria-hidden="true">${all}</svg>`;
  document.documentElement.append(box.content);
}
export const faceSvg = (key) => { drawFaces(); return `<svg viewBox="0 0 64 64"><use href="#face-${key}"/></svg>`; };
