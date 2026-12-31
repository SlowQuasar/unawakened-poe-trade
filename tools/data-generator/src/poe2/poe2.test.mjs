import test from 'node:test';
import assert from 'node:assert/strict';
import { statNumber } from './hash.mjs';
import { readFile } from 'node:fs/promises';
import { correctRules, joinSameTexts, splitChoices } from './stats.mjs';

test('stat numbers match the trade site', () => {
  assert.equal(statNumber(['base_maximum_life']), 3299347043);
  assert.equal(statNumber(['num_charm_slots']), 554899692);
});

test('every choice gets its own trade id', () => {
  const row = { ref: 'Allocates #', matchers: [{ string: 'x', value: 7 }], trade: { ids: { enchant: ['enchant.stat_1'], explicit: ['explicit.stat_1'] }, option: true } };
  const site = [['enchant.stat_1|7', 'Allocates A'], ['explicit.stat_1|7', 'Allocates A'], ['enchant.stat_1|8', 'Allocates B'], ['enchant.stat_2|7', 'Other']];
  const rows = splitChoices(row, site.map(([id, text]) => ({ id, text })));
  assert.deepEqual(rows.map(r => [r.matchers[0].string, r.trade.ids]), [
    ['Allocates A', { enchant: ['enchant.stat_1|7'], explicit: ['explicit.stat_1|7'] }],
    ['Allocates B', { enchant: ['enchant.stat_1|8'] }]
  ]);
  const grouped = splitChoices({ resolve: { strat: 'filter', test: ['Jewel', null] }, stats: [row, { ref: 'y', matchers: [], trade: { ids: {} } }] }, site.map(([id, text]) => ({ id, text })));
  assert.deepEqual(grouped[0].resolve.test, ['Jewel', 'Jewel', null]);
});

test('wrong rules of the baseline are corrected', async () => {
  for (const lang of ['en', 'ko']) {
    const read = async path => (await readFile(new URL(path, import.meta.url), 'utf8')).trim().split('\n').map(line => JSON.parse(line));
    const rules = rows => Object.fromEntries(rows.filter(r => r.resolve).map(r => [r.stats[0].id, r.resolve]));
    const made = rules(await read(`../../../../native/data/poe2/${lang}/stats.ndjson`));
    const corrected = rules(correctRules(await read(`../../baseline-poe2/${lang}/stats.ndjson`)));
    for (const id of ['local_block_chance_+%', 'recover_%_maximum_mana_on_kill', 'base_all_attributes', 'foci_mod_all_spell_damage_+%_final']) assert.deepEqual(made[id], corrected[id]);
  }
});

test('rows with the same text become one', () => {
  const stat = (ref, ...texts) => ({ ref, matchers: texts.map(string => ({ string })), trade: { ids: {} } });
  const joined = joinSameTexts([stat('a', 'x'), stat('b', 'y'), stat('c', 'x', 'y')]).rows;
  assert.deepEqual([joined.length, joined[0].stats.map(s => s.ref)], [1, ['a', 'b', 'c']]);
  const belt = { resolve: { strat: 'select', test: ['Belt', null] }, stats: [stat('local', 'x'), stat('has', 'has x')] };
  const [row] = joinSameTexts([belt, stat('global', 'x')]).rows;
  assert.deepEqual([row.resolve, row.stats.map(s => s.ref)], [{ strat: 'filter', test: ['Belt', 'Belt', null, null] }, ['local', 'has', 'has', 'global']]);
});
