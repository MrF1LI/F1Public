'use strict';
const config = __CONFIG__;
let stopped = false;
recv('cancel', () => { stopped = true; });
const seen = new Set();
const pending = [];
function scan(address, size, pattern, onMatch) {
  return new Promise(resolve => {
    try { Memory.scan(address, size, pattern, { onMatch, onError() { errors++; resolve(); }, onComplete: resolve }); }
    catch (_) { errors++; resolve(); }
  });
}
function contextAt(address, range, encoding) {
  const before = parseInt(address.sub(range.base).toString(), 16);
  const offset = Math.min(before, 8);
  const start = address.sub(offset);
  const remaining = parseInt(range.base.add(range.size).sub(start).toString(), 16);
  const size = Math.min(remaining, 256);
  const bytes = new Uint8Array(start.readByteArray(size));
  let context = '';
  if (encoding === 'UTF-16LE') {
    // Start at the match alignment, while retaining up to four preceding code units.
    const aligned = offset % 2;
    for (let i = aligned; i + 1 < bytes.length; i += 2) {
      const value = bytes[i] | (bytes[i + 1] << 8);
      context += value >= 32 && value !== 127 ? String.fromCharCode(value) : '·';
    }
  } else {
    for (const value of bytes) context += value >= 32 && value < 127 ? String.fromCharCode(value) : '·';
  }
  return context;
}
let errors = 0;
async function run() {
  const ranges = Process.enumerateRanges({ protection: 'r--', coalesce: true });
  const total = ranges.reduce((sum, range) => sum + range.size, 0) * config.patterns.length;
  let scanned = 0, count = 0, lastProgress = 0;
  send({ kind: 'attached', pid: Process.id, total, ranges: ranges.length });
  for (const range of ranges) {
    for (const pattern of config.patterns) {
      for (let offset = 0; offset < range.size; offset += config.chunkSize) {
        if (stopped) break;
        const size = Math.min(config.chunkSize + pattern.length - 1, range.size - offset);
        await scan(range.base.add(offset), size, pattern.pattern, address => {
          if (stopped) return 'stop';
          const key = address.toString() + ':' + pattern.encoding;
          if (seen.has(key)) return;
          seen.add(key);
          pending.push({ address, range, encoding: pattern.encoding });
          send({ kind: 'match', address: address.toString(), encoding: pattern.encoding,
            protection: range.protection, source: range.file ? range.file.path : 'anonymous', context: '<context pending>' });
          count++;
          if (count >= config.maxMatches) { stopped = true; return 'stop'; }
        });
        scanned += Math.min(config.chunkSize, range.size - offset);
        if (Date.now() - lastProgress > 150) {
          send({ kind: 'progress', scanned, total, matches: count, errors }); lastProgress = Date.now();
        }
        await new Promise(resolve => setImmediate(resolve));
      }
      if (stopped) break;
    }
    if (stopped) break;
  }
  // Read textual contexts after scanning, avoiding scanning copies created by the scanner itself.
  for (const hit of pending) {
    let context = '<memory became unreadable>';
    try { context = contextAt(hit.address, hit.range, hit.encoding); } catch (_) {}
    send({ kind: 'match', address: hit.address.toString(), encoding: hit.encoding,
      protection: hit.range.protection, source: hit.range.file ? hit.range.file.path : 'anonymous', context });
  }
  send({ kind: 'complete', scanned, total, matches: count, errors,
    limited: count >= config.maxMatches, cancelled: stopped && count < config.maxMatches });
}
setImmediate(() => run().catch(error => send({ kind: 'error', message: String(error) })));
