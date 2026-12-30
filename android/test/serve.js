// Runs the app's page in a normal browser, for testing without a phone:
//   android/stage.sh /tmp/www && node android/test/serve.js /tmp/www <folder of drawings> [port]
const http = require('http'), fs = require('fs'), path = require('path');
const [www, dir, port = 8790] = process.argv.slice(2);
const mime = { html: 'text/html', js: 'text/javascript', css: 'text/css', json: 'application/json', wasm: 'application/wasm', ttf: 'font/ttf' };
const files = () => fs.readdirSync(dir, { recursive: true }).filter((f) => /\.(dxf|dwg|svgz?)$/i.test(f)).map((f) => {
  const s = fs.statSync(path.join(dir, f));
  return { id: 'p:' + f, name: path.basename(f), folder: path.dirname(f) === '.' ? 'Download' : path.dirname(f), size: s.size, time: Math.round(s.mtimeMs) };
});
http.createServer((q, r) => {
  const u = new URL(q.url, 'http://x'), send = (c, t, b) => { r.writeHead(c, { 'content-type': t, 'cache-control': 'no-store' }); r.end(b); };
  try {
    if (u.pathname === '/api/start') return send(200, mime.json, 'null');
    if (u.pathname === '/api/scan') return send(200, mime.json, JSON.stringify({ access: true, files: files() }));
    if (u.pathname === '/file') {
      const f = files().find((f) => f.id === u.searchParams.get('id'));
      return f ? send(200, 'application/octet-stream', fs.readFileSync(path.join(dir, f.id.slice(2)))) : send(404, 'text/plain', '');
    }
    const p = u.pathname === '/' ? 'index.html' : path.basename(u.pathname);
    send(200, mime[p.split('.').pop()] || 'text/plain', fs.readFileSync(path.join(www, p)));
  } catch { send(404, 'text/plain', ''); }
}).listen(port, '127.0.0.1');
