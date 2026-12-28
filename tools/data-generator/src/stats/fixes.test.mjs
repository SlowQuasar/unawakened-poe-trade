import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { applyFixes } from './fixes.mjs';

const fixed = (ref, ...matchers) => applyFixes([{ ref, matchers }])[0].matchers;

test('a range of names is printed as (...)', () => {
  const advanced = text => fixed('#', { string: '#', advanced: text })[0].advanced;
  assert.equal(advanced('# to Level of all Arc(Fireball-Mana-Infused Staff) Gems'), '# to Level of all Arc(...) Gems');
  assert.equal(advanced('모든 연쇄 번개(화염구-마나 주입 지팡이) 젬 레벨 #'), '모든 연쇄 번개(...) 젬 레벨 #');
  for (const same of ['#(10-20)% increased Damage', '#(-5--3) to Strength', 'Allocates Name (Legacy) #']) assert.equal(advanced(same), same);
});

test('a fixed wording has the value it stands for', () => {
  const chance = fixed('#% chance to Freeze', { string: 'Always Freezes Enemies on Hit' }, { string: '#% chance to Freeze' });
  assert.deepEqual(chance.map(m => m.value), [100, undefined]);
  const count = text => fixed('Fires # Projectiles', { string: text }, { string: 'Fires # Projectiles' })[0].value;
  assert.deepEqual([count('Fires an additional Projectile'), count('Fires 15 Projectiles')], [1, 15]);
  // Without a number in the stat there is nothing to label wrongly.
  assert.equal(fixed('You cannot be Maimed', { string: 'Immune to Maim' }, { string: 'Immune to Maim #' })[0].value, undefined);
  assert.equal(fixed('# to X', { string: 'given' , value: 7 }, { string: '# to X' })[0].value, 7);
});

test('the data of the app already has them', async () => {
  for (const lang of ['en', 'ko']) {
    const text = await readFile(new URL(`../../../../native/data/poe1/${lang}/stats.ndjson`, import.meta.url), 'utf8');
    const rows = text.trimEnd().split('\n').map(line => JSON.parse(line));
    assert.deepEqual(applyFixes(structuredClone(rows)), rows);
  }
});
