// Runs Node's llhttp over the corpus via the internal HTTPParser binding.
const fs = require('fs');
const { HTTPParser, methods } = require('_http_common');
const lines = fs.readFileSync(process.argv[2], 'utf8').split('\n').filter(Boolean);
const kOnHeaders = HTTPParser.kOnHeaders | 0, kOnHeadersComplete = HTTPParser.kOnHeadersComplete | 0,
  kOnBody = HTTPParser.kOnBody | 0, kOnMessageComplete = HTTPParser.kOnMessageComplete | 0;
const out = [];
for (const line of lines) {
  const data = Buffer.from(line, 'hex');
  const parser = new HTTPParser();
  const lenient = process.argv[4] === 'lenient' ? (HTTPParser.kLenientAll | 0) : 0;
  parser.initialize(HTTPParser.REQUEST, {}, 16 * 1024, lenient);
  const msgs = [];
  let cur = null;
  parser[kOnHeadersComplete] = (vMaj, vMin, headers, method, url, sc, sm, upgrade, ka) => {
    cur = { method: methods[method], url, ver: vMaj + '.' + vMin, ka, upgrade, body: 0, done: false };
    msgs.push(cur);
    return 0;
  };
  parser[kOnBody] = (b) => { if (cur) cur.body += b.length; };
  parser[kOnMessageComplete] = () => { if (cur) cur.done = true; };
  let ret, err = null;
  try { ret = parser.execute(data); } catch (e) { ret = e; }
  if (ret instanceof Error) err = ret.code || ret.message;
  let fin;
  try { fin = parser.finish(); } catch (e) { fin = e; }
  const first = msgs[0];
  if (!first) { out.push(['err', String(err)].join('\t')); continue; }
  const sawMarker = msgs.some(m => m.url === '/MARKER');
  let framing;
  if (first.done && first.body === 0) framing = 'none';
  else if (first.done) framing = 'body:' + first.body;
  else framing = 'bodyopen:' + first.body + (err ? ':' + err : '');
  out.push(['ok', first.method, JSON.stringify(first.url).slice(1, -1), first.ver, first.ka ? 'ka' : 'close', framing,
    sawMarker ? 'marker' : 'nomarker', first.upgrade ? 'upgrade' : '', err ? String(err) : ''].join('\t'));
}
fs.writeFileSync(process.argv[3], out.join('\n') + '\n');
