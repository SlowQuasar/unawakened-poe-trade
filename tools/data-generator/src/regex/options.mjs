// Modifiers as the stash search sees them: which lines belong together, and the shortest text that finds them.
import { plainText } from '../stats/csd.mjs';
import { spawnWeight } from '../stats/area-mods.mjs';

const DIVIDE = { divide_by_one_hundred: 100, divide_by_ten: 10, divide_by_ten_0dp: 10, divide_by_ten_1dp: 10, divide_by_one_thousand: 1000,
  milliseconds_to_seconds: 1000, milliseconds_to_seconds_0dp: 1000, milliseconds_to_seconds_1dp: 1000, milliseconds_to_seconds_2dp: 1000,
  milliseconds_to_seconds_2dp_if_required: 1000, per_minute_to_per_second: 60, per_minute_to_per_second_0dp: 60, per_minute_to_per_second_1dp: 60,
  per_minute_to_per_second_2dp: 60, per_minute_to_per_second_2dp_if_required: 60, deciseconds_to_seconds: 10, locations_to_metres: 10 };
const IGNORED = new Set(['canonical_line', 'canonical_stat', 'markup']);

const fits = (condition, value) => condition.exclude !== undefined ? value !== condition.exclude
  : (condition.min === null || value >= condition.min) && (condition.max === null || value <= condition.max);

/** The lines of one description with the values as ranges: `text` to show, `forms` as the game may write it (one or many). */
export function render(description, language, ranges) {
  const variants = description.languages[language] ?? description.languages.English;
  const of = side => variants.find(v => v.conditions.every((c, i) => fits(c, ranges[i][side])));
  const written = [...new Set([of(1), of(0)])].filter(v => v?.template).map(v => write(v, ranges));
  if (new Set(written.map(lines => lines.length)).size > 1) throw new Error(`Number of lines depends on the value: ${written}`);
  return (written[0] ?? []).map((text, i) => ({ text, forms: [...new Set(written.map(lines => pattern(lines[i])))] }));
}

function write(variant, ranges) {
  const shown = ranges.map(range => [...range]);
  for (const { name, args } of variant.handlers) {
    const targets = args.length ? args.map(n => n - 1) : [0];
    if (name === 'negate') for (const i of targets) shown[i] = shown[i].map(v => -v);
    else if (DIVIDE[name]) for (const i of targets) shown[i] = shown[i].map(v => Math.round(v / DIVIDE[name] * 100) / 100);
    else if (!IGNORED.has(name)) throw new Error(`Unknown handler ${name}: ${variant.template}`);
  }
  let next = 0;
  return plainText(variant.template).replace(/\{(\d*)(?::([^}]*))?\}/g, (_, index, format = '') => {
    const [a, b] = [...shown[index === '' ? next++ : Number(index)]].sort((x, y) => x - y);
    return amount(a, b, format.includes('+'));
  }).split('\n').map(line => line.trim()).filter(Boolean);
}

// -(3~10) reads better than (-10~-3).
function amount(low, high, plus) {
  if (high < 0) return `-${low === high ? -low : `(${-high}~${-low})`}`;
  return `${plus && low >= 0 ? '+' : ''}${low === high ? low : `(${low}~${high})`}`;
}

export const NUMBER = /[+-]?\(-?[\d.]+~-?[\d.]+\)|[+-]?\d+(?:\.\d+)?/g;
export const pattern = line => line.replace(NUMBER, '#');

/** Joins two texts of the same line into one with the widest range. */
export function widen(a, b) {
  const numbers = text => (text.match(NUMBER) ?? []).map(n => n.startsWith('-(') ? n.match(/[\d.]+/g).map(v => -v) : n.match(/-?\d+(?:\.\d+)?/g).map(Number));
  const x = numbers(a), y = numbers(b);
  let i = 0;
  return a.replace(NUMBER, found => {
    const all = [...x[i], ...y[i++]], low = Math.min(...all), high = Math.max(...all);
    return low === high ? found : amount(low, high, found.startsWith('+'));
  });
}

export const canRoll = (weights, bases) => bases.some(tags => spawnWeight(weights, tags) > 0);

// A few texts exist as a prefix and as a suffix; the search cannot tell them apart.
const most = affixes => affixes.filter(a => a === 'prefix').length * 2 >= affixes.length ? 'prefix' : 'suffix';

/** Lines that always come together are one option. `mods`: [{ id, affix, group, lines: { ko, en } }] */
export function group(mods, languages) {
  const main = languages[0], lines = [];
  for (const mod of mods) mod.lines[main].forEach((_, i) => {
    let have = lines.find(line => mod.lines[main][i].forms.some(form => line.forms[main].has(form)));
    if (!have) {
      have = { mods: new Set(), affixes: [], groups: new Set(), text: {}, forms: Object.fromEntries(languages.map(l => [l, new Set()])) };
      lines.push(have);
    }
    have.mods.add(mod.id); have.groups.add(mod.group); have.affixes.push(mod.affix);
    for (const l of languages) {
      const { text, forms } = mod.lines[l][i], old = have.text[l];
      forms.forEach(form => have.forms[l].add(form));
      // The longer range has the wording for many.
      have.text[l] = old === undefined ? text : pattern(old) === pattern(text) ? widen(old, text) : text.includes('~') ? text : old;
    }
  });
  const options = new Map();
  for (const line of lines) {
    const key = [...line.mods].sort().join();
    if (!options.has(key)) options.set(key, { affix: most(line.affixes), group: line.groups.size === 1 ? [...line.groups][0] : null, mods: [...line.mods],
      text: Object.fromEntries(languages.map(l => [l, []])), forms: Object.fromEntries(languages.map(l => [l, []])) });
    for (const l of languages) { options.get(key).text[l].push(line.text[l]); options.get(key).forms[l].push([...line.forms[l]]); }
  }
  return [...options.values()];
}

const PLAIN = /^[\p{L}\d%][\p{L}\d% ':,]*[\p{L}\d%]$|^[\p{L}]$/u;
function* cut(text, length) {
  for (let i = 0; i + length <= text.length; i++) { const piece = text.slice(i, i + length); if (PLAIN.test(piece)) yield piece; }
}

/** The shortest text (or two joined by .*) that is in every form of one line of `own` and nowhere in `other`. */
export function piece(own, other, least = 2) {
  const small = forms => forms.map(form => form.toLowerCase());
  const mine = own.map(small), others = small(other.map(pattern));
  const longest = Math.max(...mine.flat().map(line => line.length));
  for (let length = least; length <= longest; length++)
    for (const [first, ...more] of mine) for (const found of cut(first, length))
      if (more.every(m => m.includes(found)) && !others.some(o => o.includes(found))) return found;
  // No single text: two of them in order.
  const both = (text, a, b) => { const at = text.indexOf(a); return at >= 0 && text.indexOf(b, at + a.length) >= 0; };
  let best;
  for (const [first, ...more] of mine) {
    const all = [];
    for (let length = 1; length <= 8; length++) for (let i = 0; i + length <= first.length; i++) {
      const found = first.slice(i, i + length);
      if (PLAIN.test(found)) all.push([i, found, others.filter(o => o.includes(found))]);
    }
    for (const [i, a, hold] of all) for (const [j, b] of all) {
      if (j < i + a.length || (best && a.length + b.length + 2 >= best.length)) continue;
      if (!hold.some(o => both(o, a, b)) && more.every(m => both(m, a, b))) best = `${a}.*${b}`;
    }
  }
  return best;
}

/** The text in one line of `own` that is in the fewest of `options` (each a list of forms) and never in `noise`. */
export function closest(own, options, noise, least = 2) {
  const small = forms => forms.map(form => pattern(form).toLowerCase());
  const others = options.map(small), never = small(noise);
  let best;
  for (const forms of own) {
    const [first, ...more] = small(forms);
    for (let length = least; length <= first.length; length++) for (const found of cut(first, length)) {
      if (!more.every(m => m.includes(found)) || never.some(o => o.includes(found))) continue;
      const count = others.filter(o => o.some(form => form.includes(found))).length;
      if (!best || count < best.count) best = { count, found };
    }
  }
  return best?.found;
}
