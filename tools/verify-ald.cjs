'use strict';
// Compare ALD metadata and every extracted payload against a local MeguLit reader.
// Usage: node tools/verify-ald.cjs <samples> <system35-exe> <alicesoft.cjs>
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const crypto = require('node:crypto');
const {spawnSync} = require('node:child_process');
const [root, executable, readerPath] = process.argv.slice(2);
if (!root || !executable || !readerPath) throw Error('expected samples, executable and reader module');
const reader = require(path.resolve(readerPath));
const hash = bytes => crypto.createHash('sha256').update(bytes).digest();
const walk = dir => fs.readdirSync(dir, {withFileTypes: true}).flatMap(e =>
    e.isDirectory() ? walk(path.join(dir, e.name)) : /\.ald$/i.test(e.name) ? [path.join(dir, e.name)] : []);
const command = args => {
    const r = spawnSync(executable, ['ald', ...args], {encoding: 'utf8', maxBuffer: 16 * 1024 * 1024});
    if (r.error || r.status !== 0) throw Error(r.error || r.stderr);
    return r;
};
const number = (value, length) => {
    const b = Buffer.alloc(length);
    if (length === 8) b.writeBigUInt64LE(BigInt(value)); else b.writeUIntLE(value, 0, length);
    return b;
};
const groups = new Map();
for (const file of walk(root).sort()) {
    const key = file.slice(0, -5).toUpperCase();
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(file);
}
const temporary = fs.mkdtempSync(path.join(os.tmpdir(), 'system35-oracle-'));
const report = [];
let direct = 0, total = 0;
try {
    let sequence = 0;
    for (const files of groups.values()) {
        const listed = command(['list', ...files]);
        const rows = listed.stdout.trimEnd().split('\n').filter(Boolean).map(line => line.replace(/\r$/, '').split('\t'));
        const expectedRows = [];
        const output = path.join(temporary, String(sequence++));
        command(['extract', ...files, output]);
        for (const file of files) {
            const b = fs.readFileSync(file);
            const volume = file.slice(-5, -4).toUpperCase().charCodeAt(0) - 64;
            const oracle = reader.listAld(file);
            if (!oracle) throw Error('MeguLit rejected ' + path.basename(file));
            direct++;
            const manifest = crypto.createHash('sha256');
            const payloads = crypto.createHash('sha256');
            const magics = new Set();
            for (const entry of oracle) {
                const pointerIndex = b.readUInt16LE(b.readUIntLE(0, 3) * 256 + entry.link * 3 + 1);
                const at = b.readUIntLE(pointerIndex * 3, 3) * 256;
                const headerSize = b.readUInt32LE(at);
                const timestamp = b.readBigUInt64LE(at + 8);
                const raw = b.subarray(at + 16, at + headerSize);
                const zero = raw.indexOf(0);
                if (zero < 1) throw Error('invalid raw name');
                const name = raw.subarray(0, zero);
                const payload = b.subarray(entry.offset, entry.offset + entry.size);
                const expectedHash = hash(payload);
                const extracted = fs.readFileSync(path.join(output, ...entry.name.split(/[\\/]/)));
                if (!hash(extracted).equals(expectedHash)) throw Error('payload mismatch at link ' + entry.link);
                const record = [entry.link, volume, entry.name, entry.size, entry.offset, headerSize, timestamp.toString()].map(String);
                expectedRows.push(record);
                manifest.update(Buffer.concat([number(entry.link,4), number(volume,1), number(pointerIndex,2),
                    number(at,8), number(headerSize,4), number(entry.offset,8), number(entry.size,4),
                    number(timestamp,8), number(name.length,4), name, expectedHash]));
                payloads.update(expectedHash);
                magics.add(payload.subarray(0,4).toString('hex'));
                total++;
            }
            report.push({file:path.relative(root,file),size:b.length,sha256:hash(b).toString('hex'),
                count:oracle.length,manifest:manifest.digest('hex'),payloads:payloads.digest('hex'),
                magics:[...magics],oracle:'direct'});
        }
        expectedRows.sort((a,b) => Number(a[0])-Number(b[0]));
        if (JSON.stringify(rows) !== JSON.stringify(expectedRows)) throw Error('entry-list mismatch for ' + files.map(f=>path.basename(f)).join(', '));
    }
    console.log(JSON.stringify({archives:report.length,directOracleArchives:direct,
        entries:total,matchingPayloadHashes:total,groups:groups.size,report},null,2));
} finally { fs.rmSync(temporary,{recursive:true,force:true}); }
