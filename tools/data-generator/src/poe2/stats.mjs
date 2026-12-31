import { makeMatcher, uniqueMatchers, plainText } from '../stats/csd.mjs';

export const LANGUAGE = { en: 'English', ko: 'Korean' };
export const tradeNumber = id => id.slice(id.indexOf('.') + 1).split('|')[0];
const type = id => id.slice(0, id.indexOf('.'));
// The app looks numbers up without their plus sign.
export const plain = text => plainText(text).replace(/\+#/g, '#').replace(/\r/g, '').replace(/ +\n/g, '\n').trim();
const flat = rows => rows.flatMap(row => row.stats ?? [row]);
const ids = stat => stat.trade?.ids ?? {};
const strings = stat => stat.matchers.flatMap(m => [m.string, m.advanced].filter(Boolean));

// The trade site adds these to tell its own entries apart; the game does not show them.
const shown = text => plain(text).replace(/ ?\((?:Local|Global|특정|일반)\)$/, '');

function addId(stat, id) {
  // The game shows augments as runes; both names exist on the trade site.
  const key = type(id) === 'augment' ? 'rune' : type(id);
  stat.trade.ids ??= {};
  const list = stat.trade.ids[key] ??= [];
  if (!list.includes(id)) list.push(id);
}

// Modifiers with choices ("Allocates X") have one trade id per choice, so each becomes a row of its own.
export function splitChoices(row, choices) {
  const parts = row.stats ?? [row], tests = row.resolve?.test;
  const stats = [], test = [];
  parts.forEach((stat, i) => {
    if (!stat.trade?.option) {
      stats.push(stat);
      test.push(tests?.[i] ?? null);
      return;
    }
    const numbers = new Set(Object.values(ids(stat)).flat().map(tradeNumber));
    const byText = new Map();
    for (const { id, text } of choices) {
      if (!numbers.has(tradeNumber(id))) continue;
      const value = Number(id.split('|')[1]);
      const string = plain(text);
      if (!byText.has(string)) {
        const known = stat.matchers.find(m => m.value === value);
        const matcher = { string };
        // "Oasis(Ancestral Bond-Zealot's Oath)" is how the game writes it with details shown.
        if (known?.advanced) matcher.advanced = known.advanced;
        byText.set(string, { ref: stat.ref, better: string.includes('#') ? 1 : 0, matchers: [matcher], trade: { ids: {} }, ...(stat.id ? { id: stat.id } : {}) });
      }
      addId(byText.get(string), id);
    }
    if (!byText.size) throw new Error(`No choices on the trade site: ${stat.ref}`);
    for (const choice of byText.values()) {
      stats.push(choice);
      test.push(tests?.[i] ?? null);
    }
  });
  if (!parts.some(stat => stat.trade?.option)) return [row];
  // Without a rule they never had to be told apart.
  return row.resolve ? [{ resolve: { ...row.resolve, test }, stats }] : stats;
}

// Rules of the baseline that listings on the trade site contradict, by the first modifier of the row.
const CORRECTED = {
  // Only shields and bucklers have a block chance of their own, gloves (The Celestial Brace) do not.
  'local_block_chance_+%': { strat: 'select', test: ['SHIELD', null] },
  // Not only tower shields: Arvil's Wheel is a targe.
  'recover_%_maximum_mana_on_kill': { strat: 'select', test: ['SHIELD', null] },
  // Unique weapons (Quecholli) have the one that was meant for everything else.
  base_all_attributes: { strat: 'trivial-merge' },
  // Dusk Vigil is a staff with the modifier of wands.
  'foci_mod_all_spell_damage_+%_final': { strat: 'trivial-merge' }
};

// Texts that relics have in the game and the baseline lacks.
const TEXTS = {
  ko: { stat_1890519597: [{ string: '몬스터가 주는 피해 #% 증가' }, { string: '몬스터가 주는 피해 #% 감소', negate: true }] }
};

export function correctRules(rows) {
  const left = new Set(Object.keys(CORRECTED));
  for (const row of rows) {
    const id = row.resolve && row.stats[0].id;
    if (left.delete(id)) row.resolve = structuredClone(CORRECTED[id]);
    // The Korean game says the same for all skills and for storm skills (Byrnabas).
    if (id === 'base_limit_+') {
      for (const stat of row.stats) {
        for (const { string } of [...stat.matchers]) {
          const read = plain(string);
          if (!stat.matchers.some(m => m.string === read)) stat.matchers.push({ string: read });
        }
      }
    }
  }
  if (left.size) throw new Error(`No rule to correct: ${[...left].join(', ')}`);
  return rows;
}

// Monster effectiveness: the site counts it upwards in both wordings.
const FIXED_BY_HAND = new Set(['stat_2065500219']);

function gameMatchers(description, language) {
  const variants = description.languages[LANGUAGE[language]] ?? description.languages.English;
  const result = [];
  for (const variant of variants) {
    const { matcher } = makeMatcher(variant);
    // A few translations have broken markup.
    if (matcher && !/[\[\]|]/.test(matcher.string)) result.push({ ...matcher, string: plain(matcher.string) });
  }
  return uniqueMatchers(result);
}

// A rule chooses by item category alone. With a further modifier of the same text it must also compare
// the text, so the unconditional modifiers are listed for that category too.
function extendRule(ruled, row) {
  const { strat, test } = ruled.resolve, kinds = new Set(test.filter(Boolean));
  if (strat !== 'select' || kinds.size !== 1 || row.resolve && row.resolve.strat !== 'trivial-merge') {
    throw new Error(`Cannot combine the rule of "${ruled.stats[0].ref}" with "${(row.stats ?? [row])[0].ref}"`);
  }
  const [kind] = kinds, free = ruled.stats.filter((_, i) => test[i] === null), extra = row.stats ?? [row];
  const stats = [...ruled.stats.filter((_, i) => test[i] !== null), ...free, ...free, ...extra];
  const bound = stats.length - free.length - extra.length;
  return { resolve: { strat: 'filter', test: stats.map((_, i) => i < bound ? kind : null) }, stats };
}

// Rows whose texts are the same must be one group, or the app cannot decide and drops the modifier.
export function joinSameTexts(rows) {
  const owner = new Map(), result = [];
  let joined = 0;
  for (const row of rows) {
    const texts = new Set((row.stats ?? [row]).flatMap(strings));
    const others = [...new Set([...texts].map(t => owner.get(t)).filter(Boolean))];
    let target = row;
    if (others.length) {
      const isRuled = r => r.resolve && r.resolve.strat !== 'trivial-merge';
      const ruled = [...others, row].filter(isRuled);
      if (ruled.length) {
        const rest = [...others, row].filter(r => !isRuled(r)).flatMap(r => r.stats ?? [r]);
        if (ruled.length > 1) throw new Error(`Two rules for the same text: ${ruled.map(r => r.stats[0].ref).join(' / ')}`);
        target = extendRule(ruled[0], { stats: rest });
      } else {
        target = { resolve: { strat: 'trivial-merge' }, stats: [...others, row].flatMap(r => r.stats ?? [r]) };
      }
      for (const other of others) result.splice(result.indexOf(other), 1);
      joined++;
    }
    result.push(target);
    for (const text of flat([target]).flatMap(strings)) owner.set(text, target);
  }
  return { rows: result, joined };
}

export function buildStats({ baseline, trade, english, descriptions, mapNumbers, language }) {
  const report = { addedIds: [], removedIds: [], newStats: [], newTexts: [], skippedTexts: [] };
  const known = new Set(trade.map(e => e.id));
  const choices = trade.filter(e => e.id.includes('|'));
  let rows = correctRules(structuredClone(baseline)).flatMap(row => splitChoices(row, choices));

  const byNumber = new Map();
  for (const stat of flat(rows)) {
    for (const [key, list] of Object.entries(ids(stat))) {
      stat.trade.ids[key] = list.filter(id => known.has(id) || !report.removedIds.push(id));
      if (!stat.trade.ids[key].length) delete stat.trade.ids[key];
      for (const id of stat.trade.ids[key] ?? []) if (!id.includes('|')) byNumber.set(tradeNumber(id), stat);
    }
  }
  const covered = new Set(flat(rows).flatMap(stat => Object.values(ids(stat)).flat()));
  const added = new Map();
  for (const entry of trade) {
    if (covered.has(entry.id)) continue;
    const number = tradeNumber(entry.id);
    const stat = !entry.id.includes('|') && byNumber.get(number);
    if (stat) {
      addId(stat, entry.id);
      report.addedIds.push(entry.id);
      continue;
    }
    // One row for the same modifier in several types; choices differ in their text.
    const key = entry.id.slice(entry.id.indexOf('.') + 1);
    if (!added.has(key)) {
      const description = entry.id.includes('|') ? null : descriptions.get(Number(number.replace('stat_', '')));
      const string = shown(entry.text);
      const fromGame = description ? gameMatchers(description, language) : [];
      const matchers = fromGame.some(m => m.string === string) ? fromGame : [{ string }, ...fromGame];
      const row = { ref: shown(english.get(entry.id)), better: matchers.some(m => m.string.includes('#')) ? 1 : 0, matchers, trade: { ids: {} } };
      if (description) row.id = description.stats[0];
      added.set(key, row);
      report.newStats.push({ id: entry.id, text: string, source: description?.stats.join(' ') ?? 'trade site' });
    }
    addId(added.get(key), entry.id);
  }
  rows.push(...added.values());

  for (const [number, matchers] of Object.entries(TEXTS[language] ?? {})) {
    if (!byNumber.has(number)) throw new Error(`No modifier for the text of ${number}`);
    byNumber.get(number).matchers.push(...matchers);
  }

  // The game reworded or added texts since the baseline. Never take a text another modifier already has.
  const taken = new Set(flat(rows).flatMap(strings));
  for (const [number, stat] of byNumber) {
    const description = descriptions.get(Number(number.replace('stat_', '')));
    if (!description || stat.trade.inverted || FIXED_BY_HAND.has(number)) continue;
    for (const matcher of gameMatchers(description, language)) {
      if (stat.matchers.some(m => m.string === matcher.string)) continue;
      if (taken.has(matcher.string)) { report.skippedTexts.push([number, matcher.string]); continue; }
      stat.matchers.push(matcher);
      taken.add(matcher.string);
      report.newTexts.push([number, matcher.string]);
    }
  }

  for (const stat of flat(rows)) {
    const numbers = Object.values(ids(stat)).flat().map(tradeNumber);
    if (numbers.some(n => mapNumbers.has(n))) stat.fromAreaMods = true;
    for (const m of stat.matchers) delete m.oils;
  }
  const joined = joinSameTexts(rows);
  report.joinedRows = joined.joined;
  return { rows: joined.rows, report };
}
