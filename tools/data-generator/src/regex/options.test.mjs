import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { closest, group, pattern, piece, render, widen } from './options.mjs';

const description = { languages: { English: [
  { conditions: [{ min: 1, max: 1 }], template: 'Area has an extra [Pack|pack]', handlers: [] },
  { conditions: [{ min: 1, max: null }], template: 'Area has {0} extra packs', handlers: [] },
  { conditions: [{ min: null, max: -1 }], template: '{0}% fewer packs\nand less', handlers: [{ name: 'negate', args: [1] }] }] } };

test('values become ranges and every wording is kept', () => {
  assert.deepEqual(render(description, 'English', [[1, 3]]), [{ text: 'Area has (1~3) extra packs', forms: ['Area has # extra packs', 'Area has an extra pack'] }]);
  assert.deepEqual(render(description, 'English', [[-20, -10]]).map(l => l.text), ['(10~20)% fewer packs', 'and less']);
  assert.deepEqual(render(description, 'English', [[0, 0]]), []);
  assert.throws(() => render({ languages: { English: [{ conditions: [{ min: null, max: null }], template: '{0}', handlers: [{ name: 'new' }] }] } }, 'English', [[1, 1]]));
});

test('tiers are joined', () => {
  assert.equal(widen('+(5~9)% a', '+12% a'), '+(5~12)% a');
  assert.equal(widen('-(3~5)% a', '-10% a'), '-(3~10)% a');
  assert.equal(pattern('-(3~5)% a'), '#% a');
  assert.equal(pattern('+(5~9)% a 3'), '#% a #');
});

test('lines that come together are one option, shared lines are their own', () => {
  const line = text => ({ text, forms: [text] }), mod = (id, ...texts) => ({ id, affix: 'suffix', group: null, lines: { ko: texts.map(line) } });
  const options = group([mod('fast', 'attack', 'cast'), mod('curse', 'weak'), mod('uber', 'weak', 'slow')], ['ko']);
  assert.deepEqual(options.map(o => o.text.ko), [['attack', 'cast'], ['weak'], ['slow']]);
});

test('the shortest text that finds only its own line', () => {
  assert.equal(piece([['fire damage']], ['cold damage']), 'fi');
  assert.equal(piece([['# extra shrine']], ['extra time', 'shrine chance']), 'a s');
  assert.equal(piece([['ab #% cd']], ['ab #% ef', 'gh #% cd']), 'a.*c');
  assert.equal(piece([['ab']], ['ab c']), undefined);
  assert.equal(closest([['mob power']], [['big mob power'], ['mob size']], ['po box']), 'ow');
});

for (const game of ['poe1', 'poe2']) test(`${game}: each text finds its own option only`, () => {
  const all = JSON.parse(readFileSync(new URL(`../../../../native/data/${game}/search-options.json`, import.meta.url), 'utf8'));
  for (const option of all) for (const l of ['ko', 'en']) {
    const find = new RegExp(option.find[l]), hits = o => o.text[l].some(line => find.test(pattern(line).toLowerCase()));
    assert.ok(hits(option), option.text[l][0]);
    const found = all.filter(o => o !== option && o.kind === option.kind && hits(o)).map(o => o.text[l].join(' / '));
    assert.deepEqual(found, option.also?.[l] ?? [], option.text[l][0]);
  }
});
