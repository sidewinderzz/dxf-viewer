// DXF Viewer for Android: the file list and the measuring view. The phone side (file access, the
// Android file picker, sharing) is MainActivity.java; reading and measuring is engine.wasm.
'use strict';
const $ = (s) => document.querySelector(s);
const phone = window.Phone; // missing when the page is opened in a normal browser for testing
const get = (k, d) => { try { return JSON.parse(localStorage[k]) ?? d; } catch { return d; } };
const put = (k, v) => { localStorage[k] = JSON.stringify(v); };
const set = Object.assign({
  unit: /^en-(US|LR)|^my/.test(navigator.language) ? 'in' : 'mm', mm: 2, in: 3, unitless: 'mm', px: 96,
  text: true, picture: true, theme: 'auto', sort: 'new',
}, get('settings', {}));
const save = () => put('settings', set);
// Small element builder: text always goes in as text, so nothing in a file can become markup.
function el(tag, props = {}, ...kids) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
    else if (k in e && k !== 'list') e[k] = v; else e.setAttribute(k, v);
  }
  e.append(...kids.filter((k) => k != null && k !== false));
  return e;
}
const icon = (n) => { const t = document.createElement('template'); t.innerHTML = `<svg><use href="#i-${n}"/></svg>`; return t.content.firstChild; };
let toastT;
function toast(s) { $('#toast').textContent = s; $('#toast').classList.add('on'); clearTimeout(toastT); toastT = setTimeout(() => $('#toast').classList.remove('on'), 2200); }
function copy(s) { if (phone) phone.copy(s); else navigator.clipboard?.writeText(s); toast('Copied ' + s); }

// ------------------------------------------------------------------------------- theme
let themes = [], role = {};
const osDark = matchMedia('(prefers-color-scheme: dark)');
function applyTheme() {
  const id = set.theme === 'auto' ? (osDark.matches ? 'graphite' : 'cupertino') : set.theme;
  const t = themes.find((t) => t.id === id) || themes[0];
  if (!t) return;
  role = t.r;
  for (const [k, v] of Object.entries(role)) document.documentElement.style.setProperty('--' + k, v);
  document.documentElement.style.colorScheme = t.dark ? 'dark' : 'light';
  phone?.bars(role.panelhead, role.panel, !t.dark);
  penCache.clear(); dirty();
}
osDark.addEventListener('change', applyTheme);
const rgb = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
const lum = (c) => { const [r, g, b] = c.map((v) => (v /= 255) <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
const contrast = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
const penCache = new Map();
// CAD colours are made for a black screen. Black and white follow the theme, and the others are
// darkened or lightened until they show on it.
function pen(n) {
  let c = penCache.get(n);
  if (c) return c;
  let v = [n >> 16 & 255, n >> 8 & 255, n & 255];
  const bg = rgb(role.viewbot || '#ffffff');
  if (contrast(v, bg) < 2.2) {
    if (Math.max(...v) - Math.min(...v) < 12) v = rgb(role.viewtext);
    else { const to = lum(bg) > 0.18 ? 0 : 255; for (let i = 0; i < 40 && contrast(v, bg) < 2.2; i++) v = v.map((x) => x + (to - x) * 0.05); }
  }
  c = `rgb(${v.map(Math.round)})`;
  penCache.set(n, c);
  return c;
}

// ------------------------------------------------------------------------------- file list
let files = [], type = 'ALL', shown = 0, matches = [], scanning = false;
let recent = get('recent', []);
const ext = (n) => { const e = n.split('.').pop().toUpperCase(); return e === 'SVGZ' ? 'SVG' : e; };
const fileUrl = (f) => '/file?id=' + encodeURIComponent(f.id);
const day = (t) => {
  if (!t) return '';
  const d = new Date(t), days = Math.floor((new Date().setHours(0, 0, 0, 0) - new Date(t).setHours(0, 0, 0, 0)) / 864e5);
  return days === 0 ? 'Today' : days === 1 ? 'Yesterday' : d.toLocaleDateString(undefined, { month: 'short', day: 'numeric', year: d.getFullYear() === new Date().getFullYear() ? undefined : 'numeric' });
};
async function scan() {
  if (scanning) return;
  scanning = true;
  try { const r = await (await fetch('/api/scan')).json(); files = r.files; hasAccess = r.access; put('files', files.slice(0, 3000)); } catch (e) { console.warn(e); }
  scanning = false;
  if (!$('#home').hidden) list();
}
let hasAccess = true;
files = get('files', []);
function row(f) {
  const pic = el('span', { className: 'pic' }, ext(f.name));
  const r = el('button', { className: 'item', onclick: () => openFile(f) }, pic,
    el('span', {}, el('b', { textContent: f.name }), el('small', { textContent: [day(f.time), f.folder].filter(Boolean).join(' · ') })));
  r.file = f; seen.observe(r);
  return r;
}
function list() {
  seen.disconnect();
  const box = $('#list'), q = $('#q').value.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const ok = (f) => (type === 'ALL' || ext(f.name) === type) && q.every((w) => (f.folder + '/' + f.name).toLowerCase().includes(w));
  const rec = recent.filter(ok), top = q.length ? rec : rec.slice(0, 6), ids = new Set(top.map((f) => f.id));
  matches = files.filter((f) => !ids.has(f.id) && ok(f)).sort(set.sort === 'new' ? (a, b) => b.time - a.time : (a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }));
  shown = 0;
  const at = box.scrollTop;
  box.replaceChildren();
  if (top.length) box.append(el('h2', { textContent: 'Recent' }), el('div', { className: 'items' }, ...top.map(row)));
  if (!hasAccess) {
    box.append(el('div', { className: 'ask' },
      el('p', { textContent: 'Allow access to files to list every DXF, DWG and SVG on this phone here. You can also open them one at a time without it.' }),
      el('button', { className: 'primary', textContent: 'Allow access', onclick: () => phone?.askStorage() })));
  } else if (matches.length) {
    box.append(el('h2', { textContent: 'On this phone' }), el('div', { className: 'items', id: 'all' }), el('div', { id: 'end' }));
    more(); tail.observe($('#end'));
  } else if (!top.length) {
    box.append(el('p', { className: 'empty', textContent: scanning ? 'Looking for drawings…' : q.length || type !== 'ALL' ? 'No drawing matches.' : 'No drawings on this phone yet. Open one from Google Drive or your downloads.' }));
  }
  box.scrollTop = at;
}
function more() { $('#all')?.append(...matches.slice(shown, shown += 40).map(row)); }
const tail = new IntersectionObserver((e) => { if (e[0].isIntersecting && shown < matches.length) more(); }, { root: $('#list'), rootMargin: '600px' });

// Previews: only for rows on screen, one at a time, kept in the browser cache.
const queue = []; let worker, job, jobT;
const seen = new IntersectionObserver((es) => {
  for (const e of es) {
    if (e.isIntersecting) { seen.unobserve(e.target); queue.push(e.target); }
  }
  nextPreview();
}, { root: $('#list'), rootMargin: '100px' });
const pics = new Map();
const picKey = (f) => '/preview/2/' + encodeURIComponent(f.id) + '/' + f.time + '-' + f.size;
function showPic(r, url) {
  if (!url) return;
  const i = el('i'); i.style.webkitMaskImage = i.style.maskImage = `url(${url})`;
  r.querySelector('.pic').replaceChildren(i);
}
async function nextPreview() {
  if (job) return;
  let r;
  while ((r = queue.shift()) && !r.isConnected);
  if (!r) return;
  job = r;
  const f = r.file, key = picKey(f);
  const done = (url) => { pics.set(key, url); showPic(r, url); job = null; clearTimeout(jobT); nextPreview(); };
  if (pics.has(key)) return done(pics.get(key));
  const store = await caches.open('previews').catch(() => null);
  const hit = await store?.match(key).catch(() => null);
  if (hit) return done(URL.createObjectURL(await hit.blob()));
  if (f.size > 12e6) return done('');
  worker ||= new Worker('/preview-worker.js');
  worker.onmessage = (e) => {
    if (e.data.blob) store?.put(key, new Response(e.data.blob)).catch(() => {});
    done(e.data.blob ? URL.createObjectURL(e.data.blob) : '');
  };
  const drop = () => { worker?.terminate(); worker = null; done(''); };
  worker.onerror = drop;
  jobT = setTimeout(drop, 10000);
  worker.postMessage({ id: f.id, url: fileUrl(f), px: 192 });
}

// ------------------------------------------------------------------------------- opening
let mod, en, doc, opening = 0;
const paint = () => new Promise((r) => requestAnimationFrame(() => setTimeout(r)));
async function openFile(f) {
  const n = ++opening;
  closePanel();
  $('#busy span').textContent = 'Opening ' + f.name;
  $('#busy').hidden = false;
  try {
    mod ||= await Engine.compile().catch(() => { throw new UserError('This phone’s web view is too old. Update “Android System WebView” in the Play Store, then try again.'); });
    const r = await fetch(fileUrl(f));
    if (!r.ok) throw new UserError('The file is no longer there, or this phone will not let DXF Viewer read it.');
    const bytes = new Uint8Array(await r.arrayBuffer());
    await paint();
    if (n !== opening) return;
    // A new engine per file: a crash on a damaged file cannot affect the next one.
    en = null; const e = await Engine.start(mod);
    if (n !== opening) return;
    let info;
    try { info = e.open(bytes); } catch (x) {
      if (x instanceof UserError) throw x;
      console.warn(x); throw new UserError('This file is damaged or too big for this phone.');
    }
    en = e;
    doc = { f, info, texts: en.json('texts'), img: null };
    if (info.svg?.picture) loadPicture(bytes);
    recent = [{ ...f, opened: Date.now() }, ...recent.filter((x) => x.id !== f.id)].slice(0, 30);
    put('recent', recent);
    phone?.keep(JSON.stringify(recent.map((x) => x.id)));
    expanded = false; hoverHit = null; off = new Set(info.layers.filter((l) => !l.on).map((l) => l.i));
    $('#home').hidden = true; $('#view').hidden = false;
    title(); result(); resize(); fit();
    if (!info.ext) toast('There is nothing to show in this drawing.');
  } catch (e) {
    if (n !== opening) return;
    if (!(e instanceof UserError)) console.warn(e);
    openPanel('Could not open ' + f.name, el('p', { textContent: e instanceof UserError ? e.message : 'Something went wrong while opening this file.' }));
  } finally { if (n === opening) $('#busy').hidden = true; }
}
// An SVG is also shown as the picture it is, under the measurable outlines.
async function loadPicture(bytes) {
  const d = doc;
  try {
    let blob = new Blob([bytes]);
    if (bytes[0] === 0x1f && bytes[1] === 0x8b) blob = await new Response(blob.stream().pipeThrough(new DecompressionStream('gzip'))).blob();
    const img = new Image();
    img.src = URL.createObjectURL(new Blob([blob], { type: 'image/svg+xml' }));
    await img.decode();
    d.img = img; dirty();
  } catch (e) { console.warn('picture', e); }
}
function home() {
  opening++; en = null; doc = null; $('#busy').hidden = true;
  $('#view').hidden = true; $('#home').hidden = false;
  list(); scan();
}

// ------------------------------------------------------------------------------- units
const MM = { mm: 1, in: 25.4 };
const SVG_PX = { 96: 25.4 / 96, 90: 25.4 / 90, 72: 25.4 / 72, mm: 1, in: 25.4 };
const guessed = () => doc.info.svg ? !doc.info.svg.real : doc.info.mm == null;
const mmPer = () => guessed() ? (doc.info.svg ? SVG_PX[set.px] : MM[set.unitless]) : doc.info.mm;
function num(v, dp = set[set.unit]) { const s = (v * mmPer() / MM[set.unit]).toFixed(dp); return /^-[0.]+$/.test(s) ? s.slice(1) : s; }
const len = (v) => num(v) + ' ' + set.unit;
const val = (r) => r.t === 'len' ? len(r.v) : r.t === 'ang' ? r.v.toFixed(2) + '°' : r.t === 'xy' ? `X ${num(r.v[0])}  Y ${num(r.v[1])}` : r.v;
function title() {
  const e = doc.info.ext, s = $('#v-name span');
  $('#v-name b').textContent = doc.f.name;
  s.textContent = (e ? `${num(e[2] - e[0])} × ${num(e[3] - e[1])} ${set.unit}` : 'Empty') + (guessed() ? ', size is a guess' : '');
  s.className = guessed() ? 'warn' : '';
  $('#v-unit').textContent = set.unit;
}
function unitsChanged() { save(); if (doc) { title(); result(); dirty(); } }

// ------------------------------------------------------------------------------- drawing the view
const cv = $('#c'), ctx = cv.getContext('2d'), scene = document.createElement('canvas'), sx = scene.getContext('2d');
const v = { x: 0, y: 0, k: 1, w: 1, h: 1 };
let off = new Set(), dpr = 1, sceneView = null, sceneMs = 0, frame = 0, moving = false, settle, hoverHit = null, loupe = null;
const landscape = () => matchMedia('(orientation:landscape) and (min-width:600px)').matches;
const X = (x) => v.w / 2 + (x - v.x) * v.k, Y = (y) => v.h / 2 - (y - v.y) * v.k;
const toWorld = (px, py) => [v.x + (px - v.w / 2) / v.k, v.y - (py - v.h / 2) / v.k];
function dirty() { sceneView = null; draw(); }
function draw() { if (!frame && en) frame = requestAnimationFrame(() => { frame = 0; if (en) paintView(); }); }
function resize() {
  const r = $('#stage').getBoundingClientRect();
  if (!r.width || (r.width === v.w && r.height === v.h && dpr === devicePixelRatio)) return;
  v.w = r.width; v.h = r.height; dpr = Math.min(devicePixelRatio || 1, 3);
  for (const c of [cv, scene]) { c.width = Math.round(v.w * dpr); c.height = Math.round(v.h * dpr); }
  sheetSpace(); dirty();
}
new ResizeObserver(() => { if (en && !$('#view').hidden) { const wide = v.w > v.h; resize(); if (wide !== v.w > v.h) fit(); } }).observe($('#stage'));
// Room the results take, so Fit centres the drawing in what is left.
function sheetSpace() {
  const s = $('#sheet').getBoundingClientRect();
  $('#stage').style.setProperty('--sheet', landscape() ? '0px' : s.height + 'px');
  return landscape() ? { r: s.width, b: 0 } : { r: 0, b: s.height };
}
function fit() {
  const e = doc.info.ext; if (!e) return;
  const pad = sheetSpace(), w = v.w - pad.r - 32, h = v.h - pad.b - 32, dx = e[2] - e[0], dy = e[3] - e[1];
  const k = Math.min(w / Math.max(dx, 1e-12), h / Math.max(dy, 1e-12));
  v.k = dx <= 0 && dy <= 0 ? 10 : k;
  v.x = (e[0] + e[2]) / 2 + pad.r / 2 / v.k; v.y = (e[1] + e[3]) / 2 - pad.b / 2 / v.k;
  dirty();
}
function zoomAt(px, py, f) {
  const [x, y] = toWorld(px, py), e = doc.info.ext || [0, 0, 1, 1], size = Math.max(e[2] - e[0], e[3] - e[1], 1e-9);
  v.k = Math.min(Math.max(v.k * f, 20 / size), 1e7 / size);
  v.x = x - (px - v.w / 2) / v.k; v.y = y + (py - v.h / 2) / v.k;
}
function paintScene(g, w, lines) {
  g.setTransform(dpr, 0, 0, dpr, 0, 0); g.clearRect(0, 0, w.w, w.h);
  const sv = doc.info.svg, pic = doc.img && set.picture;
  const wx = (x) => w.w / 2 + (x - w.x) * w.k, wy = (y) => w.h / 2 - (y - w.y) * w.k;
  if (pic) {
    g.fillStyle = '#fff'; g.fillRect(wx(0), wy(sv.h), sv.w * w.k, sv.h * w.k);
    g.drawImage(doc.img, wx(0), wy(sv.h), sv.w * w.k, sv.h * w.k);
    return;
  }
  g.lineWidth = lines; g.lineCap = g.lineJoin = 'round';
  strokeNums(g, en.render(w), (n) => { g.strokeStyle = pen(n); });
  if (!set.text) return;
  let left = 2500;
  const [lx, hx, ly, hy] = [w.x - w.w / 2 / w.k, w.x + w.w / 2 / w.k, w.y - w.h / 2 / w.k, w.y + w.h / 2 / w.k];
  g.textBaseline = 'alphabetic';
  for (const t of doc.texts) {
    const px = t.h * w.k;
    if (px < 3 || px > 4000 || off.has(t.l) || t.b[2] < lx || t.b[0] > hx || t.b[3] < ly || t.b[1] > hy) continue;
    if (!left--) break;
    const size = px / 0.72, lh = size * 1.21, rows = t.s.split('\n');
    g.save(); g.translate(wx(t.p[0]), wy(t.p[1])); g.rotate(-t.r);
    g.font = `${size}px Inter`; g.fillStyle = pen(t.c[0] << 16 | t.c[1] << 8 | t.c[2]);
    // Lines are left-aligned in a block, and the block hangs on its anchor.
    const bw = Math.max(...rows.map((r) => g.measureText(r).width)), top = -(1 - t.vy) * lh * rows.length;
    rows.forEach((r, i) => g.fillText(r, -t.hx * bw, top + lh * i + size * 0.97));
    g.restore();
  }
}
function paintView() {
  // A drawing too big to redraw at finger speed moves as a picture, and sharpens when it stops.
  const same = sceneView && sceneView.x === v.x && sceneView.y === v.y && sceneView.k === v.k;
  let from = null;
  if (!same) {
    if (moving && sceneMs > 20 && sceneView) from = sceneView;
    else { const t = performance.now(); paintScene(sx, v, 1.4); sceneMs = performance.now() - t; sceneView = { ...v }; }
  }
  ctx.setTransform(1, 0, 0, 1, 0, 0); ctx.clearRect(0, 0, cv.width, cv.height);
  if (from) {
    const s = v.k / from.k;
    ctx.setTransform(s, 0, 0, s, X(from.x) * dpr - s * cv.width / 2, Y(from.y) * dpr - s * cv.height / 2);
  }
  ctx.drawImage(scene, 0, 0);
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  overlay(ctx, v);
  if (loupe) paintLoupe();
}
function overlay(g, w) {
  const wx = (p) => [w.w / 2 + (p[0] - w.x) * w.k, w.h / 2 - (p[1] - w.y) * w.k];
  const onPic = doc.img && set.picture, dark = lum(rgb(role.viewbot)) < 0.3 && !onPic;
  const pick = dark ? role.acc : role.acctext, hov = dark ? role.warn : role.warntext, label = role.panel;
  g.lineWidth = 3.5; g.lineCap = 'round';
  strokeNums(g, en.highlight(w, hoverHit && !hoverHit.snap ? hoverHit.ent : -1), (n) => { g.strokeStyle = n === 2 ? hov : pick; });
  const dot = (p, c) => { g.fillStyle = c; g.beginPath(); g.arc(p[0], p[1], 4, 0, 7); g.fill(); };
  const labels = [];
  for (const z of res?.m?.viz || []) {
    let a = wx(z.a), b = z.b && wx(z.b);
    g.strokeStyle = g.fillStyle = pick; g.lineWidth = 1.5;
    if (z.t === 'dot') { dot(a, pick); continue; }
    const L = Math.hypot(b[0] - a[0], b[1] - a[1]), ux = L ? (b[0] - a[0]) / L : 1, uy = L ? (b[1] - a[1]) / L : 0, nx = -uy, ny = ux;
    if (z.t === 'guide') { g.setLineDash([6, 5]); g.beginPath(); g.moveTo(...a); g.lineTo(...b); g.stroke(); g.setLineDash([]); continue; }
    const o = (z.o || 0) * 1.3;
    if (o) {
      g.lineWidth = 1; g.beginPath();
      for (const p of [a, b]) { g.moveTo(...p); g.lineTo(p[0] + nx * (o + Math.sign(o) * 6), p[1] + ny * (o + Math.sign(o) * 6)); }
      g.stroke(); a = [a[0] + nx * o, a[1] + ny * o]; b = [b[0] + nx * o, b[1] + ny * o];
    }
    g.lineWidth = 1.8; g.beginPath(); g.moveTo(...a); g.lineTo(...b); g.stroke();
    if (L > 26) for (const [p, d] of z.t === 'rad' ? [[b, -1]] : [[a, 1], [b, -1]]) {
      g.beginPath(); g.moveTo(...p); g.lineTo(p[0] + d * ux * 12 + nx * 4.5, p[1] + d * uy * 12 + ny * 4.5); g.lineTo(p[0] + d * ux * 12 - nx * 4.5, p[1] + d * uy * 12 - ny * 4.5); g.fill();
    }
    const s = ({ rad: 'R ', dia: 'Ø ' }[z.t] || '') + len(Math.hypot(z.b[0] - z.a[0], z.b[1] - z.a[1]));
    g.font = '600 15px Inter'; const tw = g.measureText(s).width + 16;
    let m = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
    if (L < tw + 34) { const d = (o < 0 ? -1 : 1) * (Math.abs(nx) * tw / 2 + Math.abs(ny) * 14 + 8); m = [m[0] + nx * d, m[1] + ny * d]; }
    labels.push([s, tw, m]);
  }
  for (const p of res?.picks || []) if (p.snap) marker(g, wx(p.p), p.snap, pick, true);
  if (hoverHit?.snap) marker(g, wx(hoverHit.p), hoverHit.snap, hov, false);
  const used = [];
  for (const [s, tw, m] of labels) {
    // Keep the values on screen and off each other.
    if (w === v) { const p = pads; m[0] = Math.min(Math.max(m[0], tw / 2 + 6), w.w - p.r - tw / 2 - 6); m[1] = Math.min(Math.max(m[1], 20), w.h - p.b - 20); }
    for (const u of used) if (Math.abs(u[1] - m[1]) < 28 && Math.abs(u[0] - m[0]) < (u[2] + tw) / 2) m[1] = u[1] + 30;
    used.push([m[0], m[1], tw]);
    g.fillStyle = label; g.strokeStyle = pick; g.lineWidth = 1; g.beginPath();
    g.roundRect ? g.roundRect(m[0] - tw / 2, m[1] - 13, tw, 26, 6) : g.rect(m[0] - tw / 2, m[1] - 13, tw, 26);
    g.fill(); g.stroke(); g.fillStyle = role.text; g.textAlign = 'center'; g.textBaseline = 'middle';
    g.font = '600 15px Inter'; g.fillText(s, m[0], m[1] + 1); g.textAlign = 'left'; g.textBaseline = 'alphabetic';
  }
}
let pads = { r: 0, b: 0 };
function marker(g, [x, y], kind, c, fill) {
  const r = 8; g.strokeStyle = c; g.fillStyle = c; g.lineWidth = 2.5; g.beginPath();
  if (kind === 'end') g.rect(x - r, y - r, 2 * r, 2 * r);
  else if (kind === 'mid') { g.moveTo(x, y - r - 2); g.lineTo(x + r + 1, y + r); g.lineTo(x - r - 1, y + r); g.closePath(); }
  else if (kind === 'center') g.arc(x, y, r, 0, 7);
  else { g.moveTo(x - r, y - r); g.lineTo(x + r, y + r); g.moveTo(x - r, y + r); g.lineTo(x + r, y - r); }
  if (fill) { g.globalAlpha = 0.35; g.fill(); g.globalAlpha = 1; }
  g.stroke();
  if (kind === 'center') { g.lineWidth = 1.5; g.beginPath(); g.moveTo(x - 13, y); g.lineTo(x + 13, y); g.moveTo(x, y - 13); g.lineTo(x, y + 13); g.stroke(); }
}
// Hold: a magnifier above the finger, so the finger does not hide what is being picked.
const LZ = 3, LS = 176;
function paintLoupe() {
  const c = $('#loupe'), g = c.getContext('2d'), [px, py] = loupe;
  if (c.width !== Math.round(LS * dpr)) c.width = c.height = Math.round(LS * dpr);
  const [x, y] = toWorld(px, py), w = { x, y, k: v.k * LZ, w: LS, h: LS };
  paintScene(g, w, 2); g.setTransform(dpr, 0, 0, dpr, 0, 0);
  const keep = res; res = res && { ...res, m: null }; overlay(g, w); res = keep;
  g.strokeStyle = role.viewtext; g.globalAlpha = 0.6; g.lineWidth = 1; g.beginPath();
  g.moveTo(LS / 2 - 14, LS / 2); g.lineTo(LS / 2 + 14, LS / 2); g.moveTo(LS / 2, LS / 2 - 14); g.lineTo(LS / 2, LS / 2 + 14); g.stroke(); g.globalAlpha = 1;
  const up = py > LS + 60;
  c.style.left = Math.min(Math.max(px - LS / 2, 4), v.w - LS - 4) + 'px';
  c.style.top = (up ? py - LS - 56 : py + 56) + 'px';
}

// ------------------------------------------------------------------------------- fingers
const TAP = [9, 24], HOLD = [16, 24]; // reach in screen pixels: points, edges
const down = new Map(); let start = null, holdT, lastTap = 0, pinch = null;
const at = (e) => { const r = cv.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; };
const reach = (t) => [t[0] / v.k, t[1] / v.k];
cv.addEventListener('pointerdown', (e) => {
  if (!en) return;
  cv.setPointerCapture(e.pointerId); down.set(e.pointerId, at(e)); clearTimeout(holdT);
  if (down.size === 1) {
    start = { p: at(e), moved: false };
    holdT = setTimeout(() => { if (start && !start.moved && down.size === 1) { start.hold = true; phone?.buzz(); look(start.p); } }, 380);
  } else { start = null; endLoupe(); pinch = spread(); }
});
const spread = () => { const [a, b] = [...down.values()]; return { m: [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2], d: Math.max(Math.hypot(a[0] - b[0], a[1] - b[1]), 10) }; };
function look(p) {
  loupe = p; $('#loupe').hidden = false;
  hoverHit = en.json('hover', ...toWorld(...p), ...reach(HOLD));
  $('#sheet').dataset.look = '1'; hintText(hoverHit ? hoverHit.what : 'Slide to a line or point, then let go');
  draw();
}
function endLoupe() { if (loupe) { loupe = null; hoverHit = null; $('#loupe').hidden = true; result(); draw(); } }
cv.addEventListener('pointermove', (e) => {
  const was = down.get(e.pointerId); if (!was || !en) return;
  const p = at(e); down.set(e.pointerId, p);
  if (down.size === 2) {
    const n = spread(); if (!pinch) { pinch = n; return; }
    v.x -= (n.m[0] - pinch.m[0]) / v.k; v.y += (n.m[1] - pinch.m[1]) / v.k;
    zoomAt(n.m[0], n.m[1], n.d / pinch.d); pinch = n; moved(); return;
  }
  if (down.size > 2 || !start) {
    if (down.size === 1) { v.x -= (p[0] - was[0]) / v.k; v.y += (p[1] - was[1]) / v.k; moved(); }
    return;
  }
  if (start.hold) return look(p);
  if (!start.moved && Math.hypot(p[0] - start.p[0], p[1] - start.p[1]) < 9) return;
  if (!start.moved) { start.moved = true; clearTimeout(holdT); }
  v.x -= (p[0] - was[0]) / v.k; v.y += (p[1] - was[1]) / v.k; moved();
});
function moved() { moving = true; clearTimeout(settle); settle = setTimeout(() => { moving = false; draw(); }, 140); draw(); }
function up(e, cancel) {
  if (!down.delete(e.pointerId)) return;
  clearTimeout(holdT); if (down.size < 2) pinch = null;
  if (!start || down.size) return;
  const s = start; start = null;
  if (cancel) return endLoupe();
  if (s.hold) { const p = loupe; const hit = p && en.x.dv_tap(...toWorld(...p), ...reach(HOLD), 0); endLoupe(); if (hit) result(); draw(); return; }
  if (s.moved) return;
  const dbl = performance.now() - lastTap < 300; lastTap = performance.now();
  if (en.x.dv_tap(...toWorld(...s.p), ...reach(TAP), 26 / v.k)) { lastTap = 0; result(); draw(); } else if (dbl) { lastTap = 0; fit(); }
}
cv.addEventListener('pointerup', (e) => up(e, false));
cv.addEventListener('pointercancel', (e) => up(e, true));
cv.addEventListener('wheel', (e) => { if (en) { e.preventDefault(); zoomAt(...at(e), Math.exp(-e.deltaY * 0.0018)); moved(); } }, { passive: false });
cv.addEventListener('contextmenu', (e) => e.preventDefault());

// ------------------------------------------------------------------------------- results
let res = null, expanded = false;
function hintText(s) { $('#sheet').className = ''; $('#sheet').replaceChildren(el('p', { className: 'hint', textContent: s })); }
function result() {
  const box = $('#sheet');
  res = en.json('result');
  const m = res.m, picks = res.picks;
  if (!m) {
    hintText('Tap a line or hole to measure it. Tap a second one to measure between them. Hold for a magnifier.');
  } else {
    const main = m.rows.filter((r) => r.main), rest = m.rows.filter((r) => !r.main);
    const cp = (r) => copy(r.t === 'len' ? num(r.v) : val(r));
    const toggle = () => { expanded = !expanded; box.classList.toggle('open', expanded); pads = sheetSpace(); draw(); };
    box.className = expanded ? 'open' : '';
    box.replaceChildren(
      el('div', { className: 'head' }, el('b', { textContent: m.title }),
        el('button', { className: 'txt', textContent: 'Clear', onclick: () => { en.x.dv_clear(); result(); draw(); } }),
        el('button', { className: 'icon grow', onclick: toggle, ariaLabel: 'More values' }, icon('up'))),
      el('div', { className: 'main' }, ...main.map((r, i) => el('button', { className: i || r.t === 'xy' || r.t === 'text' ? 'small' : '', onclick: () => cp(r) }, el('span', { textContent: r.label }), el('strong', { textContent: val(r) })))),
      ...(picks.length === 1 ? [el('div', { className: 'next', textContent: 'Tap another item to measure between them.' })] : []),
      el('div', { className: 'rest' }, ...rest.map((r) => el('button', { className: 'row', onclick: () => cp(r) }, el('span', { textContent: r.label }), el('em', { textContent: val(r) }))),
        el('p', { textContent: [...picks.map((p, i) => `${picks.length > 1 ? i + 1 + '. ' : ''}${p.what || p.kind} on layer ${p.layer}`), picks.length > 1 && m.note].filter(Boolean).join('\n') || '', style: 'white-space:pre-line' })),
    );
  }
  pads = sheetSpace();
}

// ------------------------------------------------------------------------------- panels
function openPanel(title, ...body) {
  $('#panel').replaceChildren(el('div', { className: 'head' }, el('b', { textContent: title }), el('button', { className: 'icon', ariaLabel: 'Close', onclick: closePanel }, icon('x'))), el('div', { className: 'body' }, ...body.filter(Boolean)));
  $('#panel').hidden = $('#shade').hidden = false;
}
function closePanel() { $('#panel').hidden = $('#shade').hidden = true; }
$('#shade').addEventListener('click', closePanel);
const fact = (k, x) => el('div', { className: 'line' }, el('span', { textContent: k }), el('em', { textContent: x }));
function toggleLine(name, on, change, ...lead) {
  const b = el('button', { className: 'line', role: 'switch', onclick: () => { on = !on; b.setAttribute('aria-checked', on); change(on); } }, ...lead, el('span', { textContent: name }), el('i', { className: 'tog' }));
  b.setAttribute('aria-checked', on);
  return b;
}
function seg(opts, cur, change) {
  const s = el('div', { className: 'seg', role: 'group' }, ...opts.map(([v, t]) => { const b = el('button', { textContent: t, onclick: () => { for (const x of s.children) x.setAttribute('aria-pressed', x === b); change(v); } }); b.setAttribute('aria-pressed', v === cur); return b; }));
  return s;
}
const choice = (name, ctl) => el('div', { className: 'line' }, el('span', { textContent: name }), ctl);
function pickList(opts, cur, change) {
  const s = el('select', { onchange: () => change(s.value) }, ...opts.map(([v, t]) => el('option', { value: v, textContent: t })));
  s.value = cur; return s;
}
function layersPanel() {
  const ls = doc.info.layers;
  const flip = (l, on) => { l.on = on; en.x.dv_layer(l.i, on ? 1 : 0); on ? off.delete(l.i) : off.add(l.i); };
  const all = (on) => { ls.forEach((l) => flip(l, on)); result(); dirty(); layersPanel(); };
  const note = doc.img && set.picture && el('p', { className: 'warnbox', textContent: 'The picture always shows everything. Turn off Picture in the drawing settings to see layers switch.' });
  openPanel('Layers', note, el('div', { className: 'pair' }, el('button', { textContent: 'Show all', onclick: () => all(true) }), el('button', { textContent: 'Hide all', onclick: () => all(false) })),
    ...ls.map((l) => { const c = el('i', { className: 'sw' }); c.style.background = pen(l.color[0] << 16 | l.color[1] << 8 | l.color[2]); return toggleLine(`${l.name}  (${l.n})`, l.on, (on) => { flip(l, on); result(); dirty(); }, c); }));
}
function settingsBlock() {
  const dp = () => seg([[1, '1'], [2, '2'], [3, '3'], [4, '4']], set[set.unit], (n) => { set[set.unit] = n; unitsChanged(); });
  const dpLine = choice('Decimal places', dp());
  return [el('h3', { textContent: 'Settings' }),
    choice('Show in', seg([['in', 'in'], ['mm', 'mm']], set.unit, (u) => { set.unit = u; dpLine.lastChild.replaceWith(dp()); unitsChanged(); })), dpLine,
    toggleLine('Text in drawings', set.text, (on) => { set.text = on; save(); dirty(); }),
    choice('Colours', pickList([['auto', 'Same as phone'], ...themes.map((t) => [t.id, t.name])], set.theme, (t) => { set.theme = t; save(); applyTheme(); }))];
}
function drawingPanel() {
  const i = doc.info, e = i.ext, body = [];
  if (guessed()) {
    body.push(i.svg
      ? el('p', { className: 'warnbox', textContent: 'This SVG does not say how big it is in inches or mm, so sizes are a guess. If you know one real dimension, change “Read as” until it matches.' })
      : el('p', { className: 'warnbox', textContent: 'This file does not say what units it is in.' + (i.imperial && set.unitless === 'mm' ? ' It is marked imperial, so it may be inches.' : '') }));
    body.push(i.svg
      ? choice('Read as', pickList([['96', '96 dots per inch (Inkscape, web)'], ['72', '72 dots per inch (Illustrator)'], ['90', '90 dots per inch (old Inkscape)'], ['mm', '1 dot is 1 mm'], ['in', '1 dot is 1 inch']], String(set.px), (x) => { set.px = x; unitsChanged(); facts(); }))
      : choice('Read as', seg([['in', 'inches'], ['mm', 'mm']], set.unitless, (u) => { set.unitless = u; unitsChanged(); facts(); })));
  }
  if (i.svg?.picture) body.push(toggleLine('Picture (off shows plain outlines)', set.picture, (on) => { set.picture = on; save(); dirty(); }));
  const box = el('div');
  const facts = () => box.replaceChildren(
    ...(e ? [fact('Overall size', `${num(e[2] - e[0])} × ${num(e[3] - e[1])} ${set.unit}`)] : []),
    fact('File units', i.svg ? (i.svg.real ? 'real size given' : 'none') : i.mm == null ? 'none' : i.units),
    fact('Type', [i.kind, i.version && 'AutoCAD ' + i.version].filter(Boolean).join(', ')), fact('Items', i.entities.toLocaleString()),
    ...(i.skipped.length ? [fact('Not shown', i.skipped.map(([k, n]) => `${k} (${n})`).join(', '))] : []), fact('Folder', doc.f.folder || ''));
  facts(); body.push(box);
  if (phone) body.push(el('div', { className: 'pair' }, el('button', { textContent: 'Share', onclick: () => phone.share(doc.f.id, doc.f.name, false) }), el('button', { textContent: 'Open in another app', onclick: () => phone.share(doc.f.id, doc.f.name, true) })));
  openPanel(doc.f.name, ...body, ...settingsBlock());
}
function homeSettings() {
  openPanel('Settings', ...settingsBlock(), choice('Sort drawings by', seg([['new', 'Newest'], ['name', 'Name']], set.sort, (s) => { set.sort = s; save(); list(); })),
    fact('Version', phone ? phone.version() : 'test page'),
    el('p', { className: 'next', style: 'padding:12px 0 0', textContent: 'Free and open source (MIT). DWG reading by acadrust (MPL-2.0), SVG reading by usvg. Colour themes adapted from SolidCraft. Your drawings stay on this phone.' }));
}

// ------------------------------------------------------------------------------- buttons, start
$('#types').append(...['ALL', 'DXF', 'DWG', 'SVG'].map((t) => { const b = el('button', { textContent: t === 'ALL' ? 'All' : t, onclick: () => { type = t; for (const x of $('#types').children) x.setAttribute('aria-pressed', x === b); list(); } }); b.setAttribute('aria-pressed', t === 'ALL'); return b; }));
let qT; $('#q').addEventListener('input', () => { clearTimeout(qT); qT = setTimeout(list, 120); });
$('#q').addEventListener('keydown', (e) => { if (e.key === 'Enter') e.target.blur(); });
$('#open').onclick = () => phone ? phone.pick() : $('#test-file')?.click();
$('#home-set').onclick = homeSettings;
$('#v-back').onclick = home;
$('#v-name').onclick = $('#v-more').onclick = drawingPanel;
$('#v-layers').onclick = layersPanel;
$('#v-fit').onclick = fit;
$('#v-unit').onclick = () => { set.unit = set.unit === 'in' ? 'mm' : 'in'; unitsChanged(); };
// Called by MainActivity.
window.appBack = () => {
  if (!$('#panel').hidden) closePanel();
  else if (!$('#busy').hidden) { $('#view').hidden ? (opening++, $('#busy').hidden = true) : home(); }
  else if (!$('#view').hidden) home();
  else return false;
  return true;
};
window.appOpen = (f) => f.error ? toast(f.error) : openFile(f);
window.appResume = () => { if (!$('#home').hidden) scan(); };
window.appError = (s) => { $('#busy').hidden = true; toast(s); };
(async () => {
  themes = await (await fetch('/themes.json')).json();
  applyTheme(); list();
  await document.fonts.load('600 15px Inter').catch(() => {});
  document.fonts.load('15px Inter').then(() => dirty(), () => {});
  const f = await (await fetch('/api/start')).json();
  if (f) appOpen(f);
  scan();
  document.body.dataset.ready = '1';
})();
