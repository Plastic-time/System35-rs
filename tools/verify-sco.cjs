'use strict';
// Compare the CLI's native-layout text with a locally supplied MeguLit reader.
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const crypto = require('node:crypto');
const {spawnSync} = require('node:child_process');
const Module = require('node:module');

const hash = bytes => crypto.createHash('sha256').update(bytes).digest('hex');
const dataEvents = new Map([[3, 56], [11, 9], [17, 1], [23, 8], [197, 2]]);

function compareEvents(actual, reference, extra, ranges = []) {
    if (reference.length !== actual.length + extra) throw Error('unexpected oracle event count');
    for (let i = 0; i < actual.length; i++) {
        if (actual[i].text !== reference[i].text || actual[i].kind !== reference[i].kind) {
            throw Error(`text/kind mismatch at event ${i}`);
        }
        if (!Number.isInteger(actual[i].at) || actual[i].at !== reference[i].at) throw Error(`offset mismatch at event ${i}`);
    }
    for (const event of reference.slice(actual.length)) {
        if (!Number.isInteger(event.at)) throw Error('oracle event has no offset');
        if (!ranges.some(([start,end]) => event.at >= start && event.at < end)) {
            throw Error(`extra oracle event at ${event.at} outside DATA/TABLE`);
        }
    }
}

// The offset-instrumented reader must emit the same events as the original one.
function assertSameOracleEvents(originalEvents, offsetEvents) {
    const values = events => events.map(e => [e.kind, e.text, e.page, e.br]);
    if (JSON.stringify(values(originalEvents)) !== JSON.stringify(values(offsetEvents))) {
        throw Error('offset instrumentation changed oracle events');
    }
}

function instrumentOffsets(source) {
    const start = source.indexOf('function walk(');
    const end = source.indexOf('function scoLines(', start);
    if (start < 0 || end < 0) throw Error('reader has no supported walk source');
    let body = source.slice(start,end);
    for (const [anchor, replacement, count] of [
        ['bad=0;', 'bad=0,eventOffset=hdr;', 1],
        ['text:t,kind:', 'at:eventOffset,text:t,kind:', 1],
        ['const top=p,b=c[p];', 'const top=p,b=c[p];eventOffset=top;', 1],
        ['messageRun(c,p,utf8)', 'messageRun(c,(eventOffset=p),utf8)', 2],
    ]) {
        if (body.split(anchor).length - 1 !== count) throw Error('reader offset instrumentation anchors changed');
        body = body.split(anchor).join(replacement);
    }
    return source.slice(0,start) + body + source.slice(end);
}

function readerWithOffsets(readerPath) {
    const filename = fs.realpathSync(readerPath);
    const instrumented = new Module(filename, module);
    instrumented.filename = filename;
    instrumented.paths = Module._nodeModulePaths(path.dirname(filename));
    instrumented._compile(instrumentOffsets(fs.readFileSync(filename,'utf8')), filename);
    return instrumented.exports;
}

function collectNativeEvents(records) {
    const events = [];
    let adjacent = false;
    for (const record of records) {
        if (record.opcode === 'MESSAGE' || record.opcode === 'CHOICE') {
            const kind = record.opcode === 'CHOICE' ? 'choice' : 'text';
            const text = JSON.parse(record.operands);
            const previous = events[events.length - 1];
            if (adjacent && previous.kind === kind) previous.text += text;
            else events.push({at:record.offset, kind, text});
            adjacent = true;
        } else {
            adjacent = false;
            if (['A', ']', '$'].includes(record.opcode)) events.push({page: true});
            else if (record.opcode === 'R') events.push({br: true});
        }
    }
    return events;
}

// Group static text at native A/R/menu boundaries. H/X substitutions are not run.
function lines(events) {
    const result = [];
    let pending = '';
    function finish() {
        const line = pending.trim();
        if (line && /[^\x20-\x7e]/.test(line)) result.push(line);
        pending = '';
    }
    for (const event of events) {
        if (event.page) finish();
        else if (event.br) { if (pending) pending += '\n'; }
        else if (event.kind === 'choice') {
            finish();
            const line = event.text.trim();
            if (line) result.push(line);
        } else pending += event.text;
    }
    finish();
    return result;
}

function parseDisassembly(text) {
    const pages = new Map();
    let records;
    for (const line of text.trimEnd().split('\n')) {
        const header = /^; page=(\d+) /.exec(line);
        if (header) {
            records = [];
            if (pages.has(+header[1])) throw Error('duplicate page ID');
            pages.set(+header[1], records);
        } else {
            const fields = line.split('\t');
            if (!records || fields.length !== 4 || !/^[0-9a-f]{8}$/.test(fields[0]) || !/^(?:[0-9a-f]{2})+$/.test(fields[3])) {
                throw Error('invalid disassembly record');
            }
            records.push({offset: parseInt(fields[0], 16), opcode: fields[1], operands: fields[2], raw: fields[3]});
        }
    }
    return pages;
}

function parseText(text) {
    const pages = new Map();
    for (const line of text.trimEnd().split('\n').filter(Boolean)) {
        const fields = line.split('\t');
        if (fields.length !== 5 || !/^(text|choice)$/.test(fields[2])) throw Error('invalid text record');
        const id = +fields[0];
        if (!pages.has(id)) pages.set(id, []);
        pages.get(id).push({at:parseInt(fields[1],16), kind: fields[2], text: JSON.parse(fields[3])});
    }
    return pages;
}

function main(args) {
    const [root, executable, readerPath] = args;
    if (args.length !== 3) throw Error('usage: node tools/verify-sco.cjs <Japanese-samples> <system35-exe> <alicesoft.cjs>');
    const reader = require(path.resolve(readerPath));
    const offsetReader = readerWithOffsets(readerPath);
    const registered = new Map(fs.readFileSync(path.join(__dirname, '../crates/system35-cli/tests/data/sco-hashes.txt'), 'utf8')
        .split('\n').filter(line => line && !line.startsWith('#')).map(line => {
            const row = line.trim().split(/\s+/);
            return [row[0], row];
        }));
    const archives = [];
    function visit(directory) {
        for (const entry of fs.readdirSync(directory, {withFileTypes: true})) {
            const file = path.join(directory, entry.name);
            if (entry.isDirectory()) visit(file);
            else if (/s[a-z]\.ald$/i.test(entry.name)) archives.push(file);
        }
    }
    visit(root);
    const tempRoot = fs.realpathSync(os.tmpdir());
    const temporary = fs.mkdtempSync(path.join(tempRoot, 'system35-sco-oracle-'));
    const reports = [];
    const seen = new Set();
    try {
        function cli(command, file) {
            const output = path.join(temporary, command);
            const descriptor = fs.openSync(output, 'w');
            let result;
            try { result = spawnSync(executable, ['sco', command, file], {stdio: ['ignore', descriptor, 'pipe'], encoding: 'utf8'}); }
            finally { fs.closeSync(descriptor); }
            if (result.error || result.status !== 0) throw Error(result.error || result.stderr);
            return fs.readFileSync(output);
        }
        for (const file of archives.sort()) {
            const identity = hash(fs.readFileSync(file));
            if (!registered.has(identity) || seen.has(identity)) continue;
            const expected = registered.get(identity);
            const disassembly = cli('disasm', file);
            const text = cli('text', file);
            if (hash(disassembly) !== expected[7] || hash(text) !== expected[9]) throw Error(`${identity}: CLI fingerprint differs`);
            const pages = parseDisassembly(disassembly.toString('utf8'));
            const textPages = parseText(text.toString('utf8'));
            const entries = reader.listAld(file);
            if (!entries || entries.length !== +expected[1] || pages.size !== entries.length) throw Error('page inventory differs');
            const report = {sha256: identity, pages: 0, nativeEvents: 0, oracleEvents: 0, nativeLines: 0, oracleLines: 0, extraDataEvents: 0, differences: [], opcodes: {}};
            const descriptor = fs.openSync(file, 'r');
            try {
                for (const entry of entries) {
                    const records = pages.get(entry.link);
                    if (!records) throw Error(`missing page ${entry.link}`);
                    const sco = Buffer.alloc(entry.size);
                    if (fs.readSync(descriptor, sco, 0, sco.length, entry.offset) !== sco.length) throw Error('short SCO read');
                    const events = collectNativeEvents(records);
                    const actual = events.filter(event => event.text !== undefined);
                    compareEvents(actual, textPages.get(entry.link) || [], 0);
                    const originalEvents = reader.walk(sco);
                    const offsetEvents = offsetReader.walk(sco);
                    assertSameOracleEvents(originalEvents, offsetEvents);
                    const reference = offsetEvents.filter(event => event.text !== undefined)
                        .map(event => ({at:event.at, kind: event.kind, text: typeof event.text === 'string' ? event.text : new TextDecoder('shift_jis').decode(event.text)}));
                    const allowance = dataEvents.get(entry.link) || 0;
                    const ranges = records.filter(record => ['DATA', 'TABLE'].includes(record.opcode))
                        .map(record => [record.offset, record.offset + record.raw.length / 2]);
                    compareEvents(actual, reference, allowance, ranges);
                    const actualLines = lines(events);
                    const referenceLines = reader.scoLines(sco);
                    if (!allowance && JSON.stringify(actualLines) !== JSON.stringify(referenceLines)) {
                        throw Error(`line grouping differs on page ${entry.link}`);
                    }
                    if (allowance) {
                        if (!ranges.length) throw Error('oracle exception has no explicit data region');
                        const lineMismatches = [];
                        for (let i = 0; i < Math.max(actualLines.length, referenceLines.length); i++) {
                            if (actualLines[i] !== referenceLines[i]) lineMismatches.push(i);
                        }
                        if (entry.link === 3) {
                            if (actualLines.length !== 0 || referenceLines.length !== 4) throw Error('SET_MAP line differences changed');
                        } else {
                            const last = actualLines.length - 1;
                            if (referenceLines.length !== actualLines.length || lineMismatches.length !== 1 ||
                                lineMismatches[0] !== last || !referenceLines[last].startsWith(actualLines[last])) {
                                throw Error(`unexpected data-tail line difference on page ${entry.link}`);
                            }
                        }
                        report.differences.push({page: entry.link, extraEvents: allowance, nativeLines: actualLines.length, oracleLines: referenceLines.length,
                            lineMismatches, nativeLinesSha256: hash(JSON.stringify(actualLines)), oracleLinesSha256: hash(JSON.stringify(referenceLines)),
                            extraOffsets: reference.slice(actual.length).map(event => event.at),
                            oracleTailSha256: hash(JSON.stringify(reference.slice(actual.length))), ranges});
                    }
                    for (const record of records) {
                        if (['DATA', 'TABLE', 'MESSAGE', 'CHOICE'].includes(record.opcode)) continue;
                        const key = record.opcode === '$' ? (record.operands ? '$ open' : '$ close') : record.opcode;
                        report.opcodes[key] = (report.opcodes[key] || 0) + 1;
                    }
                    report.pages++;
                    report.nativeEvents += actual.length;
                    report.oracleEvents += reference.length;
                    report.nativeLines += actualLines.length;
                    report.oracleLines += referenceLines.length;
                    report.extraDataEvents += allowance;
                }
            } finally { fs.closeSync(descriptor); }
            if (report.nativeEvents !== +expected[8]) throw Error('text event total differs');
            reports.push(report);
            seen.add(identity);
        }
        for (const identity of registered.keys()) if (!seen.has(identity)) throw Error(`missing registered SA ${identity}`);
        return {readerSha256: hash(fs.readFileSync(readerPath)), reports};
    } finally {
        const resolved = fs.realpathSync(temporary);
        if (path.dirname(resolved) !== tempRoot || !path.basename(resolved).startsWith('system35-sco-oracle-')) throw Error('unexpected temporary directory');
        fs.rmSync(resolved, {recursive: true, force: true});
    }
}

if (require.main === module) {
    try { console.log(JSON.stringify(main(process.argv.slice(2)), null, 2)); }
    catch (error) { console.error(error.message); process.exitCode = 1; }
}
module.exports = {assertSameOracleEvents, compareEvents, collectNativeEvents, lines, parseDisassembly, parseText, instrumentOffsets};
