'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const {spawnSync} = require('node:child_process');

const script = path.join(__dirname, 'verify-ald.cjs');
const executable = process.env.SYSTEM35_TEST_EXE ||
    path.resolve(process.env.CARGO_TARGET_DIR || path.join(__dirname, '..', 'target'),
        'debug', process.platform === 'win32' ? 'system35.exe' : 'system35');

function fixture(rejectFirst) {
    const temporaryRoot = fs.realpathSync(os.tmpdir());
    const root = fs.mkdtempSync(path.join(temporaryRoot, 'system35-direct-oracle-'));
    const samples = path.join(root, 'samples');
    fs.mkdirSync(samples);
    const b = Buffer.alloc(784);
    b.writeUIntLE(1, 0, 3);
    b.writeUIntLE(2, 3, 3);
    b.writeUIntLE(3, 6, 3);
    b.set([1, 1, 0], 256);
    b.writeUInt32LE(32, 512);
    b.writeUInt32LE(3, 516);
    b.write('a', 528);
    b.write('abc', 544);
    b.set([0x4e, 0x4c, 1, 0, 16, 0, 0, 0, 1, 1], 768);
    fs.writeFileSync(path.join(samples, 'sampleA.ald'), b);
    const calls = path.join(root, 'calls.txt');
    const reader = path.join(root, 'reader.cjs');
    fs.writeFileSync(path.join(root, 'kit.cjs'), 'exports.tail = () => Buffer.alloc(16);\n');
    fs.writeFileSync(reader, `const fs = require('node:fs');
exports.listAld = () => {
 fs.appendFileSync(${JSON.stringify(calls)}, 'x');
 if (${rejectFirst} && fs.readFileSync(${JSON.stringify(calls)}).length === 1) return null;
 return [{name:'a',link:0,offset:544,size:3}];
};\n`);
    return {root, samples, calls, reader, cleanup() {
        assert.equal(path.dirname(root), temporaryRoot);
        fs.rmSync(root, {recursive:true, force:true});
    }};
}

test('accepts directly matched oracle entries', () => {
    const f = fixture(false);
    try {
        const r = spawnSync(process.execPath, [script, f.samples, executable, f.reader], {encoding:'utf8', windowsHide:true});
        assert.equal(r.status, 0, r.stderr);
        assert.equal(JSON.parse(r.stdout).matchingPayloadHashes, 1);
        assert.equal(fs.readFileSync(f.calls, 'utf8'), 'x');
    } finally { f.cleanup(); }
});

test('fails on oracle rejection without retrying', () => {
    const f = fixture(true);
    try {
        const r = spawnSync(process.execPath, [script, f.samples, executable, f.reader], {encoding:'utf8', windowsHide:true});
        assert.notEqual(r.status, 0, r.stdout);
        assert.match(r.stderr, /MeguLit rejected/);
        assert.equal(fs.readFileSync(f.calls, 'utf8'), 'x');
    } finally { f.cleanup(); }
});
