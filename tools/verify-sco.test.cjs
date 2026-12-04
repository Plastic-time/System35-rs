'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const {compareEvents, collectNativeEvents, lines, parseDisassembly, parseText} = require('./verify-sco.cjs');

test('oracle differences require the exact suffix count and matching text/kind prefix', () => {
    const text = {kind: 'text', text: 'synthetic'};
    compareEvents([text], [text, {kind: 'text', text: 'data'}], 1);
    assert.throws(() => compareEvents([text], [text], 1));
    assert.throws(() => compareEvents([text], [{...text, kind: 'choice'}, text], 1));
    assert.throws(() => compareEvents([text], [{...text, text: 'different'}, text], 1));
});

test('label fragments merge but H/X and control instructions keep event boundaries', () => {
    const records = [{opcode: 'MESSAGE', operands: '"あ"'}, {opcode: 'MESSAGE', operands: '"い"'},
        {opcode: 'H'}, {opcode: 'MESSAGE', operands: '"う"'}, {opcode: 'R'}, {opcode: 'A'},
        {opcode: '$'}, {opcode: 'CHOICE', operands: '"え"'}, {opcode: '$'}];
    assert.deepEqual(collectNativeEvents(records), [{kind: 'text', text: 'あい'}, {kind: 'text', text: 'う'},
        {br: true}, {page: true}, {page: true}, {kind: 'choice', text: 'え'}, {page: true}]);
    assert.deepEqual(lines(collectNativeEvents(records)), ['あいう', 'え']);
});

test('parsers preserve quoted Unicode and reject malformed or duplicate records', () => {
    const parsed = parseDisassembly('; page=0 magic=S350\n00000020\tMESSAGE\t"あ"\t82a0\n');
    assert.equal(parsed.get(0)[0].offset, 32);
    assert.deepEqual(parseText('0\t00000020\ttext\t"あ"\t82a0\n').get(0), [{kind: 'text', text: 'あ'}]);
    assert.throws(() => parseDisassembly('00000020\tMESSAGE\t"あ"\t82a0\n'));
    assert.throws(() => parseDisassembly('; page=0 x\n; page=0 x\n'));
    assert.throws(() => parseText('0\t20\tinvalid\t"a"\t61\n'));
});
