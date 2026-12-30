// Talks to engine.wasm (crates/dxfview-mobile). Used by the page and by the preview worker.
'use strict';
class Engine {
  static async compile() {
    const r = await fetch('/engine.wasm');
    if (!r.ok) throw new Error('engine missing');
    return WebAssembly.compile(await r.arrayBuffer());
  }
  // Not `new WebAssembly.Instance`: older Android web views refuse that on the page's own thread.
  static async start(mod) {
    const e = new Engine();
    e.x = (await WebAssembly.instantiate(mod, e.imports(mod))).exports;
    if (e.x._initialize) e.x._initialize();
    return e;
  }
  imports(mod) {
    // The few operating-system calls Rust's standard library makes.
    const mem = () => new DataView(this.x.memory.buffer);
    const sys = {
      fd_write: (fd, iov, n, out) => {
        const m = mem(); let len = 0, s = '';
        for (let i = 0; i < n; i++) {
          const p = m.getUint32(iov + i * 8, true), l = m.getUint32(iov + i * 8 + 4, true);
          s += new TextDecoder().decode(new Uint8Array(this.x.memory.buffer, p, l)); len += l;
        }
        if (s.trim()) console.warn(s.trim());
        m.setUint32(out, len, true); return 0;
      },
      clock_time_get: (id, _p, out) => {
        mem().setBigUint64(out, BigInt(Math.round((id ? performance.now() : Date.now()) * 1e6)), true); return 0;
      },
      random_get: (p, n) => { crypto.getRandomValues(new Uint8Array(this.x.memory.buffer, p, n)); return 0; },
      environ_sizes_get: (a, b) => { mem().setUint32(a, 0, true); mem().setUint32(b, 0, true); return 0; },
      environ_get: () => 0,
      proc_exit: (c) => { throw new Error('exit ' + c); },
    };
    const imports = {};
    for (const i of WebAssembly.Module.imports(mod)) {
      (imports[i.module] ||= {})[i.name] = sys[i.name] || (() => 8);
    }
    return imports;
  }
  text() {
    const p = this.x.dv_text_ptr(), n = this.x.dv_text_len();
    return new TextDecoder().decode(new Uint8Array(this.x.memory.buffer, p, n));
  }
  nums(n) { return new Float32Array(this.x.memory.buffer, this.x.dv_nums_ptr(), n); }
  open(bytes) {
    const p = this.x.dv_alloc(bytes.length);
    new Uint8Array(this.x.memory.buffer, p, bytes.length).set(bytes);
    const ok = this.x.dv_open(p, bytes.length);
    if (!ok) throw new UserError(this.text());
    return JSON.parse(this.text());
  }
  json(name, ...a) { this.x['dv_' + name](...a); return JSON.parse(this.text()); }
  render(v) { return this.nums(this.x.dv_render(v.x, v.y, v.k, v.w, v.h)); }
  highlight(v, hover) { return this.nums(this.x.dv_highlight(v.x, v.y, v.k, v.w, v.h, hover)); }
}
class UserError extends Error {}

// Strokes the engine's numbers. `pen(code)` sets the colour for each run.
function strokeNums(ctx, a, pen) {
  let i = 0, open = 0;
  ctx.beginPath();
  while (i < a.length) {
    if (a[i] === -1) {
      if (open) { ctx.stroke(); ctx.beginPath(); open = 0; }
      pen(a[i + 1]); i += 2; continue;
    }
    const end = i + 1 + 2 * a[i];
    ctx.moveTo(a[i + 1], a[i + 2]);
    for (i += 3; i < end; i += 2) ctx.lineTo(a[i], a[i + 1]);
    // One endless path is slow to stroke; many short ones are too.
    if (++open > 400) { ctx.stroke(); ctx.beginPath(); open = 0; }
  }
  if (open) ctx.stroke();
}
