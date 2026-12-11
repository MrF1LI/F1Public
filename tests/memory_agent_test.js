// Synthetic Frida API: no application processes or device data are accessed.
const fs = require('fs');
const vm = require('vm');
const memory = Buffer.alloc(2 * 1024 * 1024 + 1024);
const start = 0x1000;
const fixtures = [[40, 'HTB{first_fixture}', 'utf8'], [1024 * 1024 - 2, 'HTB{boundary_fixture}', 'utf8'], [1024 * 1024 + 400, 'HTB{wide_fixture}', 'utf16le']];
for (const [offset, value, encoding] of fixtures) memory.write(value, offset, encoding);
class Pointer {
  constructor(value) { this.value = value; }
  add(value) { return new Pointer(this.value + Number(value)); }
  sub(value) { return new Pointer(this.value - (value instanceof Pointer ? value.value : Number(value))); }
  toString() { return '0x' + this.value.toString(16); }
  readByteArray(size) { const bytes = memory.subarray(this.value - start, this.value - start + size); return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength); }
}
const config = { patterns: ['utf8', 'utf16le'].map((codec) => ({ encoding: codec === 'utf8' ? 'UTF-8' : 'UTF-16LE', pattern: Buffer.from('HTB{', codec).toString('hex').match(/../g).join(' '), length: Buffer.byteLength('HTB{', codec) })), chunkSize: 1024 * 1024, maxMatches: 1000 };
const events = [];
let cancel;
const context = { Uint8Array, Promise, Date, Set, String, Math, parseInt, setImmediate,
  Process: { id: 4321, enumerateRanges: () => [{ base: new Pointer(start), size: memory.length, protection: 'rw-' }] },
  recv: (_, handler) => { cancel = handler; },
  Memory: { scan(address, size, pattern, callbacks) {
    const needle = Buffer.from(pattern.replace(/ /g, ''), 'hex');
    const bytes = memory.subarray(address.value - start, address.value - start + size);
    let offset = -1;
    while ((offset = bytes.indexOf(needle, offset + 1)) !== -1) { if (callbacks.onMatch(new Pointer(address.value + offset), needle.length) === 'stop') break; }
    setImmediate(callbacks.onComplete);
  } },
  send: event => { events.push(event); if (event.kind === 'complete') {
    const final = events.filter(event => event.kind === 'match' && event.context !== '<context pending>');
    if (process.argv.includes('--cancel')) { if (!event.cancelled) throw new Error('Cancellation not reported'); }
    else { for (const [offset, value] of fixtures) { if (!final.some(hit => hit.address === '0x' + (start + offset).toString(16) && hit.context.includes(value))) throw new Error('Missing fixture: ' + value); } if (final.length !== 3) throw new Error('Duplicate boundary matches'); }
    console.log('Memory agent test passed: ' + (event.cancelled ? 'cancellation' : 'UTF-8, UTF-16LE, chunk overlap, contexts, deduplication'));
  } }
};
vm.runInNewContext(fs.readFileSync(require('path').join(__dirname, '../assets/memory_scan.js'), 'utf8').replace('__CONFIG__', JSON.stringify(config)), context);
if (process.argv.includes('--cancel')) setImmediate(() => cancel());
