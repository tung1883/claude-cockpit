'use strict';
// Wallpapers, from the Stage design (plainphone design-mockups: stage-backgrounds
// and stage-eclipse). There they are drawn for a phone, 360 by 760; here each is
// drawn again for the window, so circles stay round and lines keep their weight.
// `s` is how much larger the window is than that phone, by area.

// [id, name, hint, 'vn' for the Việt Nam ones, an English gloss of their name]
const WALLPAPERS = [
  ['aurora', 'Aurora', 'Blue, violet and teal glows on navy'],
  ['graphite', 'Graphite', 'Near-black, one soft light from above, a fine dot grid'],
  ['dusk', 'Dusk ridges', 'An evening sky over four flat ridges'],
  ['contour', 'Contour', 'Deep teal with map contour lines'],
  ['rising', 'Eclipse, rising', 'The eclipse dips in from the top edge'],
  ['corner', 'Eclipse, corner', 'A smaller eclipse with its bead of light, top right'],
  ['totality', 'Eclipse', 'The whole eclipse, high in the middle'],
  ['drum', 'Trống đồng', 'The face of a Đông Sơn bronze drum: its star, rings and lạc birds', 'vn', 'Bronze drum'],
  ['hongbang', 'Hồng Bàng', 'Mountains and sea at dawn, for Âu Cơ and Lạc Long Quân', 'vn', 'Mountains and sea'],
  ['sen', 'Sen', 'A lotus pond under the moon', 'vn', 'Lotus pond'],
  ['terraces', 'Ruộng bậc thang', 'Rice terraces at dusk, as in Mù Cang Chải', 'vn', 'Rice terraces'],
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

// The Tây Sơn theme's wallpapers: the face of a Đông Sơn bronze drum, and
// Hồng Bàng, the mountains and the sea of Âu Cơ and Lạc Long Quân.

const BRONZE = '#D7AE63';

/** A lạc bird in flight, as the drums draw it: a long beak, a crest, raised
 *  wings and a streaming tail. Facing +x, about `L` long, centred on 0 0. */
function lacBird(L) {
  const p = (x, y) => `${(x * L).toFixed(1)} ${(y * L).toFixed(1)}`;
  const c = (...xy) => `C${p(xy[0], xy[1])} ${p(xy[2], xy[3])} ${p(xy[4], xy[5])}`;
  return `M${p(0.62, 0)} L${p(0.27, -0.022)} L${p(0.27, 0.022)}Z` +
    `M${p(0.28, -0.03)} ${c(0.14, -0.06, 0.0, -0.06, -0.14, -0.045)} ${c(-0.24, -0.03, -0.3, -0.012, -0.36, 0)} ${c(-0.28, 0.035, -0.1, 0.055, 0.06, 0.042)} ${c(0.16, 0.036, 0.24, 0.03, 0.28, 0.03)}Z` +
    `M${p(0.07, -0.05)} ${c(0.0, -0.19, -0.09, -0.31, -0.22, -0.38)} ${c(-0.17, -0.27, -0.15, -0.15, -0.13, -0.045)}Z` +
    `M${p(0.01, -0.045)} ${c(-0.07, -0.15, -0.15, -0.23, -0.28, -0.27)} ${c(-0.21, -0.18, -0.19, -0.11, -0.17, -0.04)}Z` +
    `M${p(-0.33, -0.006)} ${c(-0.43, -0.04, -0.53, -0.09, -0.64, -0.15)} ${c(-0.53, -0.06, -0.45, -0.005, -0.34, 0.012)}Z` +
    `M${p(-0.34, 0.004)} ${c(-0.46, 0.004, -0.57, 0.025, -0.68, 0.06)} ${c(-0.56, 0.035, -0.45, 0.03, -0.33, 0.016)}Z` +
    `M${p(0.24, -0.034)} ${c(0.17, -0.09, 0.09, -0.125, 0.0, -0.135)} ${c(0.07, -0.1, 0.14, -0.07, 0.19, -0.03)}Z`;
}

/** `n` lạc birds flying round the centre at radius `r`, anticlockwise. */
function birdRing(svg, cx, cy, r, n, L, colour, opacity, turn = 0) {
  for (let i = 0; i < n; i++) {
    const a = turn + (i / n) * Math.PI * 2;
    const x = cx + r * Math.cos(a);
    const y = cy + r * Math.sin(a);
    svg.append(wallEl('path', { d: lacBird(L), fill: colour, 'fill-opacity': opacity, transform: `translate(${x.toFixed(1)} ${y.toFixed(1)}) rotate(${((a * 180) / Math.PI - 90).toFixed(2)}) scale(1 -1)` }));
  }
}

/** The drum's star: `rays` points between radii `inner` and `outer`, with a
 *  feathered V between each pair of rays. */
function drumStar(svg, cx, cy, inner, outer, rays, colour, opacity) {
  const pts = [];
  for (let i = 0; i < rays * 2; i++) {
    const a = (i / (rays * 2)) * Math.PI * 2 - Math.PI / 2;
    const r = i % 2 ? inner : outer;
    pts.push(`${(cx + r * Math.cos(a)).toFixed(1)} ${(cy + r * Math.sin(a)).toFixed(1)}`);
  }
  svg.append(wallEl('path', { d: `M${pts.join(' L')}Z`, fill: colour, 'fill-opacity': opacity }));
  let feathers = '';
  for (let i = 0; i < rays; i++) {
    const a = ((i + 0.5) / rays) * Math.PI * 2 - Math.PI / 2;
    const w = (Math.PI / rays) * 0.55;
    for (const k of [0.55, 0.72, 0.89]) {
      const tip = inner + (outer - inner) * (k - 0.25);
      const arm = inner + (outer - inner) * k;
      feathers += `M${(cx + arm * Math.cos(a - w)).toFixed(1)} ${(cy + arm * Math.sin(a - w)).toFixed(1)} L${(cx + tip * Math.cos(a)).toFixed(1)} ${(cy + tip * Math.sin(a)).toFixed(1)} L${(cx + arm * Math.cos(a + w)).toFixed(1)} ${(cy + arm * Math.sin(a + w)).toFixed(1)}`;
    }
  }
  svg.append(wallEl('path', { d: feathers, fill: 'none', stroke: colour, 'stroke-opacity': opacity * 0.8, 'stroke-width': Math.max(1, outer / 90) }));
}

function drum(svg, defs, W, H, s, aside) {
  // The drum fills the room beside the sidebar and runs off its edges.
  const cx = (aside + W) / 2;
  const cy = H * 0.5;
  const R = Math.max(W - aside, H) * 0.62;
  svg.append(wallEl('rect', { width: W, height: H, fill: '#120A08' }),
    wallEl('rect', { width: W, height: H, fill: wallGlow(defs, cx, cy, R * 1.1, '#5A3418', 0.75) }),
    wallEl('rect', { width: W, height: H, fill: wallGlow(defs, cx, cy, R * 0.32, '#C98B3A', 0.2) }));
  const line = (r, opacity, width = 1) => svg.append(wallEl('circle', { cx, cy, r: r * R, fill: 'none', stroke: BRONZE, 'stroke-opacity': opacity, 'stroke-width': width * Math.max(0.6, s * 0.7) }));
  const w = Math.max(0.6, s * 0.7);

  drumStar(svg, cx, cy, 0.045 * R, 0.135 * R, 14, BRONZE, 0.3);

  // Bands from the middle out: tangent circles, ladders, birds, zigzags.
  const circles = (r, n, size, opacity) => {
    let d = '';
    for (let i = 0; i < n; i++) {
      const a = (i / n) * Math.PI * 2;
      const b = ((i + 1) / n) * Math.PI * 2;
      const [x, y] = [cx + r * R * Math.cos(a), cy + r * R * Math.sin(a)];
      svg.append(wallEl('circle', { cx: x.toFixed(1), cy: y.toFixed(1), r: (size * R).toFixed(1), fill: 'none', stroke: BRONZE, 'stroke-opacity': opacity, 'stroke-width': w }),
        wallEl('circle', { cx: x.toFixed(1), cy: y.toFixed(1), r: (size * R * 0.28).toFixed(1), fill: BRONZE, 'fill-opacity': opacity }));
      // The tangent from this circle's outer side to the next one's inner side.
      const [ox, oy] = [cx + (r + size) * R * Math.cos(a + 0.02), cy + (r + size) * R * Math.sin(a + 0.02)];
      const [ix, iy] = [cx + (r - size) * R * Math.cos(b - 0.02), cy + (r - size) * R * Math.sin(b - 0.02)];
      d += `M${ox.toFixed(1)} ${oy.toFixed(1)} L${ix.toFixed(1)} ${iy.toFixed(1)}`;
    }
    svg.append(wallEl('path', { d, fill: 'none', stroke: BRONZE, 'stroke-opacity': opacity * 0.8, 'stroke-width': w }));
  };
  const ladder = (r1, r2, n, opacity) => {
    let d = '';
    for (let i = 0; i < n; i++) {
      const a = (i / n) * Math.PI * 2;
      d += `M${(cx + r1 * R * Math.cos(a)).toFixed(1)} ${(cy + r1 * R * Math.sin(a)).toFixed(1)} L${(cx + r2 * R * Math.cos(a)).toFixed(1)} ${(cy + r2 * R * Math.sin(a)).toFixed(1)}`;
    }
    svg.append(wallEl('path', { d, fill: 'none', stroke: BRONZE, 'stroke-opacity': opacity, 'stroke-width': w }));
  };
  const zigzag = (r1, r2, n, opacity) => {
    const pts = [];
    for (let i = 0; i <= n * 2; i++) {
      const a = (i / (n * 2)) * Math.PI * 2;
      const r = (i % 2 ? r2 : r1) * R;
      pts.push(`${(cx + r * Math.cos(a)).toFixed(1)} ${(cy + r * Math.sin(a)).toFixed(1)}`);
    }
    svg.append(wallEl('path', { d: `M${pts.join(' L')}`, fill: 'none', stroke: BRONZE, 'stroke-opacity': opacity, 'stroke-width': w }));
  };

  line(0.15, 0.5); line(0.158, 0.35);
  circles(0.18, 22, 0.014, 0.4);
  line(0.202, 0.35); ladder(0.206, 0.226, 120, 0.3); line(0.23, 0.35);
  birdRing(svg, cx, cy, 0.29 * R, 10, 0.08 * R, BRONZE, 0.3);
  line(0.35, 0.38); zigzag(0.356, 0.378, 90, 0.3); line(0.384, 0.38);
  circles(0.41, 40, 0.017, 0.3);
  line(0.436, 0.32); ladder(0.44, 0.462, 200, 0.24); line(0.466, 0.32);
  birdRing(svg, cx, cy, 0.545 * R, 18, 0.105 * R, BRONZE, 0.22, 0.12);
  line(0.63, 0.3); zigzag(0.636, 0.66, 150, 0.22); line(0.666, 0.3);
  circles(0.7, 64, 0.02, 0.2);
  line(0.73, 0.24); ladder(0.734, 0.756, 300, 0.16); line(0.76, 0.24);
  for (const [r, o] of [[0.82, 0.18], [0.86, 0.14], [0.93, 0.1], [1, 0.08]]) line(r, o);
  // A darker edge, as bronze darkens away from where hands have rubbed it.
  svg.append(wallEl('rect', { width: W, height: H, fill: wallGradient(defs, 'radialGradient', { cx, cy, r: Math.hypot(W, H) * 0.62, gradientUnits: 'userSpaceOnUse' }, [[0, '#120A08', 0], [0.55, '#120A08', 0.1], [1, '#120A08', 0.8]]) }));
}

function hongbang(svg, defs, W, H, s, aside) {
  // Laid out in the room beside the sidebar: `X` is a share of that width.
  const X = (f) => aside + (W - aside) * f;
  // Dawn: lacquer red above, rose and gold at the horizon.
  const horizon = H * 0.64;
  const sky = wallGradient(defs, 'linearGradient', { x1: 0, y1: 0, x2: 0, y2: 1 },
    [[0, '#1A0B12', 1], [0.3, '#3A1220', 1], [0.5, '#7A2430', 1], [0.6, '#C2533A', 1], [0.64, '#E89A57', 1], [1, '#E89A57', 1]]);
  const [sx, sy, sr] = [X(0.84), horizon - 30 * s, 74 * s];
  svg.append(wallEl('rect', { width: W, height: H, fill: sky }),
    wallEl('circle', { cx: sx, cy: sy, r: sr * 3.4, fill: wallGlow(defs, sx, sy, sr * 3.4, '#FFB066', 0.5) }),
    wallEl('circle', { cx: sx, cy: sy, r: sr, fill: '#FFD08A', 'fill-opacity': 0.95 }));
  drumStar(svg, sx, sy, sr * 0.3, sr * 0.86, 14, '#C8502F', 0.5);
  svg.append(wallEl('circle', { cx: sx, cy: sy, r: sr * 0.93, fill: 'none', stroke: '#C8502F', 'stroke-opacity': 0.45, 'stroke-width': 1.4 * Math.max(0.6, s * 0.7) }));

  // The sea, for Lạc Long Quân: waves drawn as rows of arcs.
  const wave = `wall${++wallCount}`;
  const ww = 34 * Math.max(0.5, s);
  const pattern = wallEl('pattern', { id: wave, width: ww, height: ww / 2, patternUnits: 'userSpaceOnUse' });
  let arcs = '';
  for (const [ox, oy] of [[0, ww / 2], [ww, ww / 2], [ww / 2, 0], [ww / 2, ww]]) {
    for (const k of [0.92, 0.66, 0.4]) arcs += `M${(ox - (ww / 2) * k).toFixed(2)} ${oy.toFixed(2)} A${((ww / 2) * k).toFixed(2)} ${((ww / 2) * k).toFixed(2)} 0 0 1 ${(ox + (ww / 2) * k).toFixed(2)} ${oy.toFixed(2)}`;
  }
  pattern.append(wallEl('rect', { width: ww, height: ww / 2, fill: '#0F3A44' }),
    wallEl('path', { d: arcs, fill: 'none', stroke: '#8FD3C8', 'stroke-opacity': 0.32, 'stroke-width': 1.1 }));
  defs.append(pattern);
  svg.append(wallEl('rect', { y: horizon, width: W, height: H - horizon, fill: `url(#${wave})` }),
    wallEl('rect', { y: horizon, width: W, height: H - horizon, fill: wallGradient(defs, 'linearGradient', { x1: 0, y1: 0, x2: 0, y2: 1 }, [[0, '#E89A57', 0.45], [0.25, '#0F3A44', 0.1], [1, '#06161B', 0.7]]) }),
    wallEl('rect', { x: sx - sr * 1.6, y: horizon, width: sr * 3.2, height: H - horizon, fill: wallGradient(defs, 'radialGradient', { cx: 0.5, cy: 0, r: 0.5 }, [[0, '#FFD08A', 0.5], [1, '#FFD08A', 0]]) }));

  // The mountains, for Âu Cơ: karst islands rising from the sea, as in Hạ
  // Long Bay. Farther ones are rosier; each stands on its own waterline.
  const rand = wallRandom(19);
  const isles = [
    // base (share of the sea's depth), from, to (shares of W), tower height, colour
    [0, 0, 0.5, 0.3, '#7A3347'], [0, 0.6, 0.74, 0.12, '#7A3347'],
    [0.08, 0, 0.36, 0.34, '#4E2236'], [0.06, 0.9, 1.04, 0.16, '#4E2236'],
    [0.3, -0.04, 0.24, 0.42, '#2A1424'],
    [1.05, -0.06, 0.14, 0.5, '#150A12'],
  ];
  for (const [deep, from, to, tall, colour] of isles) {
    const base = horizon + (H - horizon) * deep;
    const [x0, x1] = [X(from), X(to)];
    // Steep towers with rounded tops, on a lower mound that carries them.
    const towers = [[(x0 + x1) / 2, (x1 - x0) * 0.42, H * tall * 0.28, 2]];
    const count = 2 + Math.round(((x1 - x0) / (W - aside)) * 9);
    for (let i = 0; i < count; i++) {
      const at = x0 + (x1 - x0) * (0.12 + 0.76 * ((i + 0.2 + rand() * 0.6) / count));
      towers.push([at, (x1 - x0) * (0.035 + rand() * 0.04) + 10 * s, H * tall * (0.45 + rand() * 0.55), 2.8]);
    }
    let d = `M${x0.toFixed(1)} ${base.toFixed(1)}`;
    for (let x = x0; x <= x1; x += 3) {
      let rise = 0;
      for (const [c, w, h, k] of towers) rise = Math.max(rise, h * Math.exp(-((Math.abs(x - c) / w) ** k)));
      // Taper to the waterline at both ends.
      const edge = Math.min(1, (x - x0) / ((x1 - x0) * 0.08), (x1 - x) / ((x1 - x0) * 0.08));
      d += ` L${x.toFixed(1)} ${(base - rise * Math.max(0, edge)).toFixed(1)}`;
    }
    svg.append(wallEl('path', { d: `${d} L${x1.toFixed(1)} ${base.toFixed(1)}Z`, fill: colour }));
  }
  // Mist where the mountains meet the sea.
  svg.append(wallEl('rect', { y: horizon - 60 * s, width: W, height: 120 * s, fill: wallGradient(defs, 'linearGradient', { x1: 0, y1: 0, x2: 0, y2: 1 }, [[0, '#F2B27A', 0], [0.5, '#F2B27A', 0.16], [1, '#F2B27A', 0]]) }));

  // Lạc birds crossing the dawn.
  for (const [x, y, size, opacity] of [[0.5, 0.16, 46, 0.55], [0.6, 0.1, 34, 0.45], [0.66, 0.2, 28, 0.4], [0.9, 0.08, 38, 0.35]]) {
    svg.append(wallEl('path', { d: lacBird(size * s), fill: '#2A0E14', 'fill-opacity': opacity, transform: `translate(${X(x).toFixed(1)} ${(H * y).toFixed(1)}) rotate(-8)` }));
  }
}

// More of Vietnam: a lotus pond and rice terraces. Each keeps the middle of the room beside the sidebar
// quiet, where the empty workspace shows its text.

/** A lotus leaf seen at a slant: an ellipse with its notch and veins. */
function lotusLeaf(svg, defs, cx, cy, rx, light, dark) {
  const ry = rx * 0.42;
  const notch = 0.09;
  const at = (a, k = 1) => `${(cx + rx * k * Math.cos(a)).toFixed(1)} ${(cy + ry * k * Math.sin(a)).toFixed(1)}`;
  const turn = Math.PI * 0.5;
  svg.append(wallEl('path', {
    d: `M${cx.toFixed(1)} ${cy.toFixed(1)} L${at(turn + notch)} A${rx.toFixed(1)} ${ry.toFixed(1)} 0 1 1 ${at(turn - notch)}Z`,
    fill: wallGradient(defs, 'radialGradient', { cx: 0.5, cy: 0.45, r: 0.6 }, [[0, light, 1], [1, dark, 1]]),
  }));
  let veins = '';
  for (let i = 0; i < 11; i++) {
    const a = turn + notch + ((Math.PI * 2 - notch * 2) * (i + 0.5)) / 11;
    veins += `M${cx.toFixed(1)} ${cy.toFixed(1)} L${at(a, 0.92)}`;
  }
  svg.append(wallEl('path', { d: veins, fill: 'none', stroke: '#B9E0A0', 'stroke-opacity': 0.18, 'stroke-width': Math.max(0.8, rx / 90) }),
    wallEl('ellipse', { cx, cy, rx: rx * 0.07, ry: ry * 0.07, fill: '#B9E0A0', 'fill-opacity': 0.25 }));
}

/** A lotus flower on its stem, its petals fanned; `open` 0 is a bud. */
function lotusFlower(svg, defs, x, y, size, open, stemTo) {
  svg.append(wallEl('path', { d: `M${x.toFixed(1)} ${y.toFixed(1)} Q${(x - size * 0.3).toFixed(1)} ${((y + stemTo) / 2).toFixed(1)} ${(x + size * 0.1).toFixed(1)} ${stemTo.toFixed(1)}`, fill: 'none', stroke: '#2D5C3B', 'stroke-width': Math.max(1.4, size / 22) }));
  const petal = (angle, len, w, colours) => {
    const L = size * len;
    const W = size * w;
    svg.append(wallEl('path', {
      d: `M0 0 C${-W} ${-0.35 * L} ${-W * 0.6} ${-0.85 * L} 0 ${-L} C${W * 0.6} ${-0.85 * L} ${W} ${-0.35 * L} 0 0Z`,
      fill: wallGradient(defs, 'linearGradient', { x1: 0, y1: 1, x2: 0, y2: 0 }, [[0, colours[0], 1], [1, colours[1], 1]]),
      transform: `translate(${x.toFixed(1)} ${y.toFixed(1)}) rotate(${angle})`,
    }));
  };
  const back = ['#FBE3EA', '#E8829F'];
  const front = ['#FFF1F4', '#D9577C'];
  if (open) {
    for (const a of [-62, -38, 38, 62]) petal(a * open, 0.9, 0.3, back);
    for (const a of [-20, 20]) petal(a * open, 1, 0.34, back);
    svg.append(wallEl('ellipse', { cx: x, cy: y - size * 0.22, rx: size * 0.2, ry: size * 0.09, fill: '#F2C14E' }));
    for (const a of [-30, 0, 30]) petal(a * open, 0.78, 0.3, front);
  } else {
    petal(-8, 1, 0.3, back);
    petal(8, 0.95, 0.28, front);
  }
}

function sen(svg, defs, W, H, s, aside) {
  const X = (f) => aside + (W - aside) * f;
  svg.append(wallEl('rect', { width: W, height: H, fill: wallGradient(defs, 'linearGradient', { x1: 0, y1: 0, x2: 0, y2: 1 }, [[0, '#0A1A20', 1], [0.55, '#0F2C2C', 1], [1, '#133A31', 1]]) }));
  const [mx, my, mr] = [X(0.84), H * 0.15, 30 * s];
  svg.append(wallEl('circle', { cx: mx, cy: my, r: mr * 6, fill: wallGlow(defs, mx, my, mr * 6, '#F4E6C4', 0.16) }),
    wallEl('circle', { cx: mx, cy: my, r: mr, fill: '#F6EBD0', 'fill-opacity': 0.92 }),
    wallEl('ellipse', { cx: mx, cy: H * 0.5, rx: mr * 1.6, ry: H * 0.22, fill: wallGradient(defs, 'radialGradient', { cx: 0.5, cy: 0.5, r: 0.5 }, [[0, '#F6EBD0', 0.12], [1, '#F6EBD0', 0]]) }));
  // Ripples on the still water.
  for (const [x, y, r] of [[0.3, 0.42, 60], [0.62, 0.3, 40], [0.5, 0.6, 80]]) {
    for (const k of [1, 1.6, 2.3]) svg.append(wallEl('ellipse', { cx: X(x), cy: H * y, rx: r * k * s, ry: r * k * s * 0.3, fill: 'none', stroke: '#9FD8C8', 'stroke-opacity': 0.08 / k, 'stroke-width': 1 }));
  }
  // Leaves round the edges, farther ones first and smaller.
  const leaves = [[0.97, 0.42, 0.55], [0.0, 0.5, 0.7], [0.88, 0.62, 0.6], [0.14, 0.7, 0.7], [0.4, 0.8, 0.55], [0.66, 0.82, 0.75], [0.96, 0.84, 1], [0.04, 0.92, 1.2], [0.28, 0.98, 1], [0.55, 1.02, 1.1], [0.82, 1.04, 1.2]];
  const flowers = [[0.13, 0.6, 1, 0.68], [0.86, 0.5, 0.9, 0.58], [0.95, 0.36, 0, 0.42], [0.04, 0.4, 0, 0.48]];
  const size = Math.max(W - aside, H) * 0.11;
  for (const [x, y, k] of leaves) {
    const near = y > 0.75;
    lotusLeaf(svg, defs, X(x), H * y, size * k * (near ? 1.4 : 1.1), near ? '#3E7D52' : '#33694A', near ? '#1D4530' : '#1A3B2C');
    for (const [fx, fy, open, at] of flowers) if (Math.abs(at - y) < 0.06 && Math.abs(fx - x) < 0.12) lotusFlower(svg, defs, X(fx), H * fy, size * 0.42, open, H * at);
  }
}

function terraces(svg, defs, W, H, s, aside) {
  const X = (f) => aside + (W - aside) * f;
  const horizon = H * 0.42;
  svg.append(wallEl('rect', { width: W, height: H, fill: wallGradient(defs, 'linearGradient', { x1: 0, y1: 0, x2: 0, y2: 1 }, [[0, '#10172A', 1], [0.25, '#2C2B4A', 1], [0.42, '#B8735A', 1], [0.5, '#E2A066', 1]]) }),
    wallEl('circle', { cx: X(0.78), cy: horizon - 20 * s, r: 120 * s, fill: wallGlow(defs, X(0.78), horizon - 20 * s, 120 * s, '#FFD08A', 0.6) }),
    wallEl('circle', { cx: X(0.78), cy: horizon - 20 * s, r: 22 * s, fill: '#FFE2A8' }));
  // Far mountains.
  for (const [lift, colour, seed] of [[0.1, '#5E5A78', 3], [0.05, '#433F5C', 5]]) {
    const rand = wallRandom(seed);
    const waves = [0, 1, 2].map(() => [1 + rand() * 2, rand() * 6]);
    let d = `M0 ${H}`;
    for (let x = 0; x <= W + 8; x += 8) {
      const t = x / W;
      d += ` L${x} ${(horizon + 30 * s - H * lift * (0.6 + 0.4 * Math.sin(t * 5 * waves[0][0] + waves[0][1]) * Math.sin(t * 3 * waves[1][0] + waves[1][1]))).toFixed(1)}`;
    }
    svg.append(wallEl('path', { d: `${d} L${W + 8} ${H}Z`, fill: colour }));
  }
  // The terraces: steps cut round two hills, closer together far away.
  const hill = (x) => H * 0.2 * Math.exp(-(((x - X(0.22)) / (W * 0.16)) ** 2)) + H * 0.15 * Math.exp(-(((x - X(0.8)) / (W * 0.14)) ** 2)) + H * 0.06 * Math.exp(-(((x - X(0.5)) / (W * 0.1)) ** 2));
  const rand = wallRandom(31);
  const rows = 44;
  const lines = [];
  for (let k = 0; k <= rows; k++) {
    const t = k / rows;
    const base = horizon + 30 * s + (H - horizon) * 1.08 * t ** 1.45;
    const phase = rand() * 6;
    const pts = [];
    for (let x = -10; x <= W + 10; x += 8) pts.push([x, base - hill(x) * (1 - t * 0.75) + 3 * s * Math.sin(x / (50 * s) + phase) * (0.3 + t)]);
    lines.push(pts);
  }
  const path = (pts) => pts.map(([x, y]) => `${x} ${y.toFixed(1)}`).join(' L');
  const golds = ['#8A7428', '#9A8230', '#7E6A22', '#A08A36', '#6F7A2C'];
  for (let k = 0; k < rows; k++) {
    const depth = k / rows;
    const flooded = rand() < 0.16;
    const d = `M${path(lines[k])} L${path(lines[k + 1].slice().reverse())}Z`;
    svg.append(wallEl('path', { d, fill: flooded ? '#C98A6A' : golds[Math.floor(rand() * golds.length)], 'fill-opacity': flooded ? 0.75 : 1 }));
    // The riser below this step's lip, then the lip itself catching the light.
    const riser = lines[k + 1].map(([x, y]) => [x, y - Math.max(1.5, 5 * s * depth)]);
    svg.append(wallEl('path', { d: `M${path(lines[k + 1])} L${path(riser.slice().reverse())}Z`, fill: '#2B2310', 'fill-opacity': 0.55 }),
      wallEl('path', { d: `M${path(lines[k])}`, fill: 'none', stroke: '#F6D98E', 'stroke-opacity': (0.55 - depth * 0.25).toFixed(2), 'stroke-width': 0.8 + depth * 1.4 }));
  }
  // Evening falls over the nearest rows.
  svg.append(wallEl('rect', { width: W, height: H, fill: wallGradient(defs, 'linearGradient', { x1: 0, y1: 0, x2: 0, y2: 1 }, [[0.5, '#140E12', 0], [1, '#140E12', 0.55]]) }));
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
  else if (id === 'drum') drum(svg, defs, W, H, s, aside);
  else if (id === 'hongbang') hongbang(svg, defs, W, H, s, aside);
  else if (id === 'sen') sen(svg, defs, W, H, s, aside);
  else if (id === 'terraces') terraces(svg, defs, W, H, s, aside);
  else eclipse(svg, defs, W, H, s, id, aside);
  return svg;
}

let wallpaperNow = 'aurora';

/** Puts wallpaper `id` behind the app. Aurora is the stylesheet's own. */
function setWallpaper(id) {
  wallpaperNow = WALLPAPERS.some(([key]) => key === id) ? id : 'aurora';
  document.body.dataset.wall = wallpaperNow;
  // The wallpaper decides the colours: the Việt Nam ones bring Tây Sơn's.
  document.body.classList.toggle('tay-son', WALLPAPERS.find(([key]) => key === wallpaperNow)[3] === 'vn');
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
