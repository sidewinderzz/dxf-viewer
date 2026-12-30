// Draws the small previews in the file list, away from the screen's thread. The page replaces this
// worker if a file takes too long.
'use strict';
importScripts('/engine.js');
let mod;
onmessage = async (e) => {
  const { id, url, px } = e.data;
  try {
    mod ||= await Engine.compile();
    const r = await fetch(url);
    if (!r.ok) throw new Error('unreadable');
    // A new engine per file, so one bad file cannot spoil the next.
    const en = await Engine.start(mod);
    const info = en.open(new Uint8Array(await r.arrayBuffer()));
    if (!info.ext) throw new Error('nothing to draw');
    const [x0, y0, x1, y1] = info.ext, w = Math.max(x1 - x0, 1e-9), h = Math.max(y1 - y0, 1e-9);
    const c = new OffscreenCanvas(px, px), g = c.getContext('2d');
    g.lineWidth = Math.max(1, px / 90); g.strokeStyle = '#000'; g.lineCap = 'round';
    strokeNums(g, en.render({ x: (x0 + x1) / 2, y: (y0 + y1) / 2, k: Math.min(px / w, px / h) * 0.9, w: px, h: px }), () => {});
    postMessage({ id, blob: await c.convertToBlob(), size: [w, h], mm: info.mm });
  } catch (err) { postMessage({ id, error: String(err.message || err) }); }
};
