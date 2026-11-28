'use strict';
// Wallpapers, from the Stage design (plainphone design-mockups: stage-backgrounds
// and stage-eclipse). There they are drawn for a phone, 360 by 760; here each is
// drawn again for the window, so circles stay round and lines keep their weight.
// `s` is how much larger the window is than that phone, by area.

const WALLPAPERS = [
  ['aurora', 'Aurora', 'Blue, violet and teal glows on navy'],
  ['graphite', 'Graphite', 'Near-black, one soft light from above, a fine dot grid'],
  ['dusk', 'Dusk ridges', 'An evening sky over four flat ridges'],
  ['contour', 'Contour', 'Deep teal with map contour lines'],
  ['rising', 'Eclipse, rising', 'The eclipse dips in from the top edge'],
  ['corner', 'Eclipse, corner', 'A smaller eclipse with its bead of light, top right'],
  ['totality', 'Eclipse', 'The whole eclipse, high in the middle'],
];

let wallCount = 0;
const wallEl = (tag, attrs = {}) => {
  const el = document.createElementNS('http://www.w3.org/2000/svg', tag);
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, String(v));
  return el;
};

/** The same stars and wobbles every time: a small seeded generator. */
function wallRandom(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** A gradient from `stops` of [offset, colour, opacity], under a fresh id. */
function wallGradient(defs, kind, attrs, stops) {
  const id = `wall${++wallCount}`;
  const g = wallEl(kind, { id, ...attrs });
  for (const [offset, color, opacity] of stops) g.append(wallEl('stop', { offset, 'stop-color': color, 'stop-opacity': opacity }));
  defs.append(g);
  return `url(#${id})`;
}

const wallGlow = (defs, x, y, r, color, opacity) => wallGradient(defs, 'radialGradient', { cx: x, cy: y, r, gradientUnits: 'userSpaceOnUse' }, [[0, color, opacity], [1, color, 0]]);

function graphite(svg, defs, W, H, s) {
  const dots = `wall${++wallCount}`;
  const pattern = wallEl('pattern', { id: dots, width: 18, height: 18, patternUnits: 'userSpaceOnUse' });
  pattern.append(wallEl('circle', { cx: 1.5, cy: 1.5, r: 1.05, fill: '#FFFFFF', 'fill-opacity': 0.11 }));
  defs.append(pattern);
  svg.append(
    wallEl('rect', { width: W, height: H, fill: '#0D0E11' }),
    wallEl('rect', { width: W, height: H, fill: wallGlow(defs, W / 2, -60 * s, Math.max(560 * s, W * 0.62), '#3A3F4E', 0.85) }),
    wallEl('rect', { width: W, height: H, fill: `url(#${dots})` }),
    wallEl('rect', { width: W, height: H, fill: wallGradient(defs, 'linearGradient', { x1: 0, y1: 0, x2: 0, y2: 1 }, [[0, '#0D0E11', 0], [0.7, '#0D0E11', 0.25], [1, '#0D0E11', 0.75]]) }));
}

function dusk(svg, defs, W, H, s) {
  const sky = wallGradient(defs, 'linearGradient', { x1: 0, y1: 0, x2: 0, y2: 1 },
    [[0, '#15142B', 1], [0.42, '#2E2250', 1], [0.64, '#6D3A63', 1], [0.77, '#C4685A', 1], [1, '#C4685A', 1]]);
  const [sx, sy] = [W * 0.73, H * 0.705];
  svg.append(wallEl('rect', { width: W, height: H, fill: sky }),
    wallEl('circle', { cx: sx, cy: sy, r: 150 * s, fill: wallGlow(defs, sx, sy, 150 * s, '#FFB070', 0.55) }),
    wallEl('circle', { cx: sx, cy: sy, r: 42 * s, fill: '#FFC784', 'fill-opacity': 0.9 }));
  // Four ridges, the farthest first: where each lies, how much it rises and falls.
  const rand = wallRandom(7);
  for (const [at, rise, color] of [[0.74, 0.03, '#6E3C5E'], [0.81, 0.035, '#4A2C4E'], [0.89, 0.022, '#2F2040'], [0.935, 0.025, '#1B1530']]) {
    const waves = [0, 1, 2].map(() => [1 + rand() * 2.5, rand() * Math.PI * 2]);
    let d = `M0 ${H}`;
    for (let x = 0; x <= W + 8; x += 8) {
      const t = x / W;
      const y = H * (at + rise * (0.6 * Math.sin(t * Math.PI * waves[0][0] + waves[0][1]) + 0.3 * Math.sin(t * Math.PI * 2 * waves[1][0] + waves[1][1]) + 0.1 * Math.sin(t * Math.PI * 6 * waves[2][0] + waves[2][1])));
      d += ` L${x.toFixed(1)} ${y.toFixed(1)}`;
    }
    svg.append(wallEl('path', { d: `${d} L${W + 8} ${H}Z`, fill: color }));
  }
}

function contour(svg, defs, W, H, s) {
  svg.append(wallEl('rect', { width: W, height: H, fill: '#0B1A1C' }),
    wallEl('rect', { width: W, height: H, fill: wallGlow(defs, W * 0.83, H * 0.16, 460 * s, '#1C4A47', 0.75) }));
  // Rings round three hilltops, fading outwards; every fifth is a stronger line.
  const rand = wallRandom(11);
  const hills = [[0.17, 0.22], [0.94, 0.68], [0.22, 1.0]];
  if (W > H * 1.3) hills.push([0.58, -0.05]);
  for (const [hx, hy] of hills) {
    const shape = [0, 1, 2, 3].map(() => [rand() * 0.16, rand() * Math.PI * 2]);
    const tilt = rand() * Math.PI;
    for (let k = 0; k < 17; k++) {
      const radius = (18 + 19 * k) * s;
      const points = [];
      for (let i = 0; i <= 120; i++) {
        const a = (i / 120) * Math.PI * 2;
        // Farther rings wander more, as contours do away from a summit.
        const wobble = 1 + (shape[0][0] * Math.sin(2 * a + shape[0][1]) + shape[1][0] * Math.sin(3 * a + shape[1][1]) + shape[2][0] * 0.6 * Math.sin(5 * a + shape[2][1] + k * 0.15)) * (0.5 + k / 24);
        const r = radius * wobble;
        const x = W * hx + r * Math.cos(a) * 1.12 * Math.cos(tilt) - r * Math.sin(a) * 0.9 * Math.sin(tilt);
        const y = H * hy + r * Math.cos(a) * 1.12 * Math.sin(tilt) + r * Math.sin(a) * 0.9 * Math.cos(tilt);
        points.push(`${x.toFixed(1)} ${y.toFixed(1)}`);
      }
      const strong = k % 5 === 4;
      const opacity = Math.max(0.018, 0.161 - 0.009 * k) * (strong ? 2 : 1);
      svg.append(wallEl('path', { d: `M${points.join(' L')}Z`, fill: 'none', stroke: '#7FE3C8', 'stroke-opacity': opacity.toFixed(3), 'stroke-width': strong ? 1.5 : 1 }));
    }
  }
}

// The eclipse, measured from the design's Totality: streamers of the corona as
// four-cornered shapes around a moon of radius 66, with their opacities.
const STREAMERS = [
  [[[59.8, 27.9], [131, 45.1], [110.7, 83.4], [56.6, 34]], 0.1],
  [[[-20.4, 62.8], [-24.1, 136.5], [-77.5, 114.9], [-28.9, 59.3]], 0.075],
  [[[-64.2, -15.2], [-137.3, -19.3], [-126.6, -56.4], [-62.5, -21.1]], 0.09],
  [[[-21.1, -62.5], [-60.8, -124.6], [-9.7, -138.3], [-13, -64.7]], 0.07],
  [[[50.3, -42.7], [98, -98], [118.8, -71.4], [53.6, -38.5]], 0.08],
];

function eclipse(svg, defs, W, H, s, where, aside) {
  // Rising is the large one, its bead hidden above the edge. The whole one
  // stands above the middle of the room beside the sidebar, clear of the text
  // shown there when no pane is open.
  const big = where === 'rising';
  const r = (big ? 112 : where === 'totality' ? 56 : 66) * s;
  const [ex, ey] = { rising: [W * 0.656, -0.39 * r], corner: [W - 22 * s, 50 * s], totality: [(aside + W) / 2, Math.max(r * 1.55, H * 0.26)] }[where];
  svg.append(wallEl('rect', { width: W, height: H, fill: '#000' }),
    wallEl('rect', { width: W, height: H, fill: wallGlow(defs, W * 0.11, H * 0.92, 300 * s, '#5A6EBE', 0.17) }),
    wallEl('rect', { width: W, height: H, fill: wallGlow(defs, W * 0.89, H * 0.78, 240 * s, '#8C5AAA', 0.12) }),
    wallEl('rect', { width: W, height: H, fill: wallGlow(defs, ex, 0, 260 * s, '#FFC896', 0.1) }));
  // As many stars as the design has for its area, mostly faint.
  const rand = wallRandom(3);
  const stars = Math.round((176 * W * H) / (360 * 760));
  for (let i = 0; i < stars; i++) {
    const faint = rand();
    svg.append(wallEl('circle', { cx: (rand() * W).toFixed(1), cy: (rand() * H).toFixed(1), r: rand() < 0.3 ? 1.3 : 0.75, fill: '#fff', 'fill-opacity': (0.18 + 0.76 * faint * faint).toFixed(2) }));
  }
  const corona = big
    ? [[0, 0], [0.416, 0], [0.431, 0.72], [0.458, 0.34], [0.511, 0.15], [0.637, 0.065], [0.809, 0.025], [1, 0]]
    : [[0, 0], [0.292, 0], [0.31, 0.72], [0.343, 0.34], [0.407, 0.15], [0.56, 0.065], [0.769, 0.025], [1, 0]];
  const colours = ['#FFECCD', '#FFECCD', '#FFF1DC', '#FFE4BE', '#FFD6AA', '#FFC896', '#FFBE8C', '#FFBE8C'];
  // The corona's light starts at the moon's edge, so it follows the moon's size.
  const reach = big ? (r * 262) / 112 : (r * 216) / 66;
  svg.append(wallEl('circle', { cx: ex, cy: ey, r: reach, fill: wallGradient(defs, 'radialGradient', { cx: ex, cy: ey, r: reach, gradientUnits: 'userSpaceOnUse' }, corona.map(([o, a], i) => [o, colours[i], a])) }));
  const soft = `wall${++wallCount}`;
  const filter = wallEl('filter', { id: soft, x: '-60%', y: '-60%', width: '220%', height: '220%' });
  filter.append(wallEl('feGaussianBlur', { stdDeviation: 7 * (r / 66) }));
  defs.append(filter);
  const k = r / 66;
  for (const [corners, opacity] of STREAMERS) {
    svg.append(wallEl('path', { d: `M${corners.map(([x, y]) => `${(ex + x * k).toFixed(1)} ${(ey + y * k).toFixed(1)}`).join(' L')}Z`, fill: '#FFE6C8', 'fill-opacity': opacity, filter: `url(#${soft})` }));
  }
  svg.append(wallEl('circle', { cx: ex, cy: ey, r, fill: '#000', stroke: '#FFF4E1', 'stroke-opacity': 0.92, 'stroke-width': 1.6 }));
  if (!big) {
    // The bead: the last of the sun, at the moon's upper right.
    const [bx, by] = [ex + r * 0.7074, ey - r * 0.7068];
    svg.append(wallEl('circle', { cx: bx, cy: by, r: 22 * k, fill: wallGlow(defs, bx, by, 22 * k, '#FFF0DA', 0.95) }),
      wallEl('circle', { cx: bx, cy: by, r: 3.4 * k, fill: '#fff' }));
  }
}

/** The wallpaper `id` drawn for a W by H area, as an SVG element. */
function wallpaperDrawing(id, W, H, aside = 0) {
  const svg = wallEl('svg', { viewBox: `0 0 ${W} ${H}`, width: W, height: H, preserveAspectRatio: 'xMidYMid slice', 'aria-hidden': 'true' });
  const defs = wallEl('defs');
  svg.append(defs);
  const s = Math.sqrt(W * H) / Math.sqrt(360 * 760);
  if (id === 'graphite') graphite(svg, defs, W, H, s);
  else if (id === 'dusk') dusk(svg, defs, W, H, s);
  else if (id === 'contour') contour(svg, defs, W, H, s);
  else eclipse(svg, defs, W, H, s, id, aside);
  return svg;
}

let wallpaperNow = 'aurora';

/** Puts wallpaper `id` behind the app. Aurora is the stylesheet's own. */
function setWallpaper(id) {
  wallpaperNow = WALLPAPERS.some(([key]) => key === id) ? id : 'aurora';
  document.body.dataset.wall = wallpaperNow;
  const app = document.getElementById('app');
  app.querySelector(':scope > .wallpaper')?.remove();
  if (wallpaperNow === 'aurora') return;
  const layer = document.createElement('div');
  layer.className = 'wallpaper';
  const aside = document.querySelector('.side')?.getBoundingClientRect().right || 0;
  layer.append(wallpaperDrawing(wallpaperNow, Math.max(320, innerWidth), Math.max(240, innerHeight), aside));
  app.prepend(layer);
}

let wallpaperTimer = 0;
window.addEventListener('resize', () => {
  clearTimeout(wallpaperTimer);
  // Drawn again for the new shape, once the window has settled.
  wallpaperTimer = setTimeout(() => { if (wallpaperNow !== 'aurora') setWallpaper(wallpaperNow); }, 250);
});
