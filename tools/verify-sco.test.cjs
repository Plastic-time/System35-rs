'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const {assertSameOracleEvents, compareEvents, collectNativeEvents, lines, parseDisassembly, parseText, instrumentOffsets} = require('./verify-sco.cjs');

test('offset instrumentation rejects unsupported reader shapes before using them', () => {
    const source = 'function walk(c){let bad=0;const f=()=>({text:t,kind:k});const top=p,b=c[p];messageRun(c,p,utf8);messageRun(c,p,utf8);}function scoLines(){}';
    assert.match(instrumentOffsets(source), /at:eventOffset/);
    assert.throws(() => instrumentOffsets(source.replace('bad=0;', 'bad = 0;')), /anchors changed/);
    assert.throws(() => instrumentOffsets('function walk(){}'), /no supported walk/);
});

test('extra oracle events require offsets inside a half-open explicit data region', () => {
    const actual = [{at:32, kind:'text', text:'native'}];
    const extra = {at:100, kind:'text', text:'data'};
    assert.throws(() => compareEvents(actual, [...actual, extra], 1, [[101,110]]), /outside/);
    assert.throws(() => compareEvents(actual, [...actual, {...extra, at:110}], 1, [[100,110]]), /outside/);
    assert.throws(() => compareEvents(actual, [...actual, {kind:'text',text:'data'}], 1, [[100,110]]), /offset/);
    assert.throws(() => compareEvents(actual, [{...actual[0], at:33}], 0, []), /offset/);
    compareEvents(actual, [...actual, extra], 1, [[100,110]]);
});

test('oracle differences require the exact suffix count and matching text/kind prefix', () => {
    const text = {at:32, kind: 'text', text: 'synthetic'};
    compareEvents([text], [text, {at:40, kind: 'text', text: 'data'}], 1, [[40,41]]);
    assert.throws(() => compareEvents([text], [text], 1));
    assert.throws(() => compareEvents([text], [{...text, kind: 'choice'}, text], 1));
    assert.throws(() => compareEvents([text], [{...text, text: 'different'}, text], 1));
});

test('label fragments merge but H/X and control instructions keep event boundaries', () => {
    const records = [{offset:32, opcode: 'MESSAGE', operands: '"あ"'}, {offset:34, opcode: 'MESSAGE', operands: '"い"'},
        {opcode: 'H'}, {offset:40, opcode: 'MESSAGE', operands: '"う"'}, {opcode: 'R'}, {opcode: 'A'},
        {opcode: '$'}, {offset:49, opcode: 'CHOICE', operands: '"え"'}, {opcode: '$'}];
    assert.deepEqual(collectNativeEvents(records), [{at:32, kind: 'text', text: 'あい'}, {at:40, kind: 'text', text: 'う'},
        {br: true}, {page: true}, {page: true}, {at:49, kind: 'choice', text: 'え'}, {page: true}]);
    assert.deepEqual(lines(collectNativeEvents(records)), ['あいう', 'え']);
});

test('parsers preserve quoted Unicode and reject malformed or duplicate records', () => {
    const parsed = parseDisassembly('; page=0 magic=S350\n00000020\tMESSAGE\t"あ"\t82a0\n');
    assert.equal(parsed.get(0)[0].offset, 32);
    assert.deepEqual(parseText('0\t00000020\ttext\t"あ"\t82a0\n').get(0), [{at:32, kind: 'text', text: 'あ'}]);
    assert.throws(() => parseDisassembly('00000020\tMESSAGE\t"あ"\t82a0\n'));
    assert.throws(() => parseDisassembly('; page=0 x\n; page=0 x\n'));
    assert.throws(() => parseText('0\t20\tinvalid\t"a"\t61\n'));
});

test('offset instrumentation must not change any oracle event value', () => {
    const events = [{at:32, kind:'text', text:'a'}, {br:true}, {page:true}];
    assertSameOracleEvents(events.map(({at, ...e}) => e), events);
    for (const changed of [{kind:'choice'}, {text:'b'}, {br:true}, {page:true}]) {
        assert.throws(() => assertSameOracleEvents(events, [{...events[0], ...changed}, ...events.slice(1)]), /changed oracle events/);
    }
    assert.throws(() => assertSameOracleEvents(events, events.slice(1)), /changed oracle events/);
});
