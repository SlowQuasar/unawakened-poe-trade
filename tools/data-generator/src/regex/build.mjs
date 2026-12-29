// Builds native/data/<game>/search-options.json, the modifiers of the regex page, from the installed games (read-only).
// Usage: node src/regex/build.mjs poe1|poe2 [Content.ggpk]
import { writeFile, mkdir } from 'node:fs/promises';
import { openTables, root } from '../items/tables.mjs';
import { parseCsd, plainText } from '../stats/csd.mjs';
import { canRoll, closest, group, piece, render } from './options.mjs';

const game = process.argv[2], poe2 = game === 'poe2';
if (!['poe1', 'poe2'].includes(game)) throw new Error('Usage: build.mjs poe1|poe2 [Content.ggpk]');
const db = await openTables(process.argv[3] ?? (poe2 ? 'C:\\Daum Games\\Path of Exile2\\Content.ggpk' : 'D:\\Kakaogames\\Path of Exile\\Content.ggpk'), { poe2 });
const LANGUAGES = { ko: 'Korean', en: 'English' }, langs = Object.keys(LANGUAGES);
const TABLETS = { breach: 'breach', expedition: 'expedition', delirium: 'delirium', ritual: 'ritual', map_boss: 'overseer', abyss: 'abyss', incursion: 'temple', generic: 'irradiated' };
const KINDS = poe2 ? [
  { kind: 'waystone', files: ['stat', 'endgame_map', 'map'], base: /^Waystone \(Tier/, domains: [6, 28], extra: [['map']], words: 'map', summed: /_from_map$/ },
  { kind: 'tablet', files: ['stat', 'endgame_map', 'map', 'tablet'], base: / Tablet$/, domains: [36], extra: [], words: 'tower_augment' },
] : [{ kind: 'map', files: ['stat', 'map'], base: /^(Map \(Tier \d+\)|Nightmare Map)$/, domains: [5], extra: [['uber_tier_map', 'has_uber_map_prefix'], ['uber_tier_map', 'has_uber_map_suffix']], words: 'map',
  summed: /^map_(drop_scaling|item_drop_rarity|pack_size)_\+%$|_from_uber_mod$/ }];

try {
  const [mods, stats, tags, bases, koBases, koMods, words, koWords] = await Promise.all([
    db.table('Mods'), db.table('Stats'), db.table('Tags'), db.table('BaseItemTypes'), db.table('BaseItemTypes', 'ko'), db.table('Mods', 'ko'), db.table('Words'), db.table('Words', 'ko')]);
  const clientStrings = { en: await db.table('ClientStrings'), ko: await db.table('ClientStrings', 'ko') };
  const tag = i => tags[i].Id.trim();
  const statOf = (mod, n) => stats[mod[poe2 ? `Stat${n}` : `StatsKey${n}`]]?.Id;
  const valueOf = (mod, n) => poe2 ? [...mod[`Stat${n}Value`]] : [mod[`Stat${n}Min`], mod[`Stat${n}Max`]];
  const weights = mod => (mod.SpawnWeight_TagsKeys ?? mod.SpawnWeight_Tags).map((t, i) => [tag(t), mod.SpawnWeight_Values[i]]);
  const output = [], report = {};
  for (const { kind, files, base, domains, extra, words: named, summed } of KINDS) {
    const byStat = new Map(), influence = { ko: [], en: [] };
    for (const file of files) {
      const path = poe2 ? `data/statdescriptions/${file === 'stat' ? '' : `${file}_`}stat_descriptions.csd`
        : `metadata/statdescriptions/${file === 'stat' ? '' : `${file}_`}stat_descriptions.txt`;
      let text;
      try { text = await db.text(path); } catch { text = await db.text(path.replace(/txt$/, 'csd')); }
      for (const d of parseCsd(text, path).descriptions) {
        for (const id of d.stats) byStat.set(id, d);
        if (d.languages.English.some(v => /^Area is influenced by/.test(v.template))) for (const l of langs) influence[l].push(...(d.languages[LANGUAGES[l]] ?? []).map(v => plainText(v.template)));
      }
    }
    const own = bases.flatMap((b, i) => base.test(b.Name) ? [{ name: { en: b.Name, ko: koBases[i].Name }, tags: (b.Tags ?? b.TagsKeys).map(tag) }] : []);
    const implicits = new Set(bases.filter(b => base.test(b.Name)).flatMap(b => b.Implicit_Mods ?? b.Implicit_ModsKeys ?? []));
    const tagSets = [...own.map(b => b.tags), ...extra];
    const lines = mod => {
      const values = new Map();
      // The rewards of all modifiers are added up in the upper part of the item, not written as lines.
      for (let n = 1; n <= 8; n++) if (statOf(mod, n) && !summed?.test(statOf(mod, n))) values.set(statOf(mod, n), valueOf(mod, n));
      const seen = [...new Set([...values.keys()].map(id => byStat.get(id)).filter(d => d?.stats.some(id => values.get(id)?.some(v => v !== 0))))];
      return Object.fromEntries(langs.map(l => [l, seen.flatMap(d => render(d, LANGUAGES[l], d.stats.map(id => values.get(id) ?? [0, 0])))]));
    };
    const rolls = [], noise = { ko: [], en: [] }, silent = [], desecrated = new Set();
    mods.forEach((mod, i) => {
      if (!domains.includes(mod.Domain)) return;
      const rolling = [1, 2].includes(mod.GenerationType) && canRoll(weights(mod), tagSets);
      if (rolling) {
        for (const [l, m] of [['en', mod], ['ko', koMods[i]]]) if (m.Name) noise[l].push(plainText(m.Name));
        if (mod.Domain === 28) desecrated.add(mod.Id);
        const only = weights(mod).filter(([t, w]) => w > 0).map(([t]) => t);
        const place = only.length === 1 ? TABLETS[only[0].replace('tower_augment_', '')] : undefined;
        const text = lines(mod);
        if (!text.ko.length) return silent.push(mod.Id);
        if (text.ko.length !== text.en.length) throw new Error(`${mod.Id}: ${JSON.stringify(text)}`);
        rolls.push({ id: mod.Id, affix: mod.GenerationType === 1 ? 'prefix' : 'suffix', group: mod.Domain === 28 ? 'desecrated' : place ?? null, lines: text });
      } else if (implicits.has(i) || /^(InstilledMapDelirium|MapDeliriumOrb)/.test(mod.Id)) for (const l of langs) noise[l].push(...lines(mod)[l].flatMap(line => line.forms));
    });
    // What else is written on such an item.
    const strings = /^(ItemDisplayMap|ItemDescription(Map|PrecursorTablet)$|ItemDisplay(Corrupted|Mirrored|Identified|Unidentified)|ItemPopup(Corrupted|Mirrored|Unidentified))/;
    for (const l of langs) {
      noise[l].push(...influence[l], ...own.map(b => b.name[l]), ...clientStrings[l].filter(s => strings.test(s.Id)).map(s => plainText(s.Text)));
      const table = l === 'ko' ? koWords : words;
      words.forEach((w, i) => { if ([1, 2].includes(w.Wordlist) && canRoll(w.SpawnWeight_Tags.map((t, n) => [tag(t), w.SpawnWeight_Values[n]]), [[named]])) noise[l].push(table[i].Text2 || table[i].Text); });
    }
    const options = group(rolls, langs);
    // The same text from elsewhere (delirium on a waystone) cannot be told apart.
    for (const l of langs) { const own = new Set(options.flatMap(o => o.forms[l].flat())); noise[l] = noise[l].filter(text => !own.has(text)); }
    const missing = [], together = [];
    for (const option of options) {
      option.find = {};
      for (const l of langs) {
        const others = options.filter(o => o !== option).flatMap(o => o.forms[l].flat());
        option.find[l] = piece(option.forms[l], [...others, ...noise[l]], l === 'ko' ? 2 : 3);
        if (option.find[l]) continue;
        // Its whole text is a part of others: the text that finds the fewest of them.
        const rest = options.filter(o => o !== option);
        option.find[l] = closest(option.forms[l], rest.map(o => o.forms[l].flat()), noise[l], l === 'ko' ? 2 : 3);
        if (!option.find[l]) { missing.push(`${l}: ${option.text[l].join(' / ')}`); continue; }
        option.also = { ...option.also, [l]: rest.filter(o => o.forms[l].flat().some(f => f.toLowerCase().includes(option.find[l]))).map(o => o.text[l].join(' / ')) };
        together.push(`${l}: ${option.find[l]} = ${option.text[l].join(' / ')} + ${option.also[l].join(' + ')}`);
      }
    }
    report[kind] = { bases: own.length, rolls: rolls.length, desecrated: desecrated.size, options: options.length, silent, missing, together, noise: noise.ko.length };
    console.log(kind, report[kind]);
    const ids = new Set();
    for (const o of options) {
      // Kept in the saved searches of the users.
      let id = o.mods[0];
      for (let n = 2; ids.has(id); n++) id = `${o.mods[0]}#${n}`;
      ids.add(id);
      output.push({ id, kind, affix: o.affix, ...(o.group ? { group: o.group } : {}), text: o.text, find: o.find, ...(o.also ? { also: o.also } : {}) });
    }
    await mkdir(`${root}tools/data-generator/out`, { recursive: true });
    await writeFile(`${root}tools/data-generator/out/regex-${kind}.json`, JSON.stringify({ options, noise }, null, 1));
  }
  if (!await db.ggpk.unchanged()) throw new Error('The game was patched while reading');
  await writeFile(`${root}native/data/${game}/search-options.json`, '[\n' + output.map(o => JSON.stringify(o)).join(',\n') + '\n]\n');
} finally { await db.ggpk.close(); }
