// Builds native/data/poe2 from the installed Kakao client (read-only), the trade lists in snapshots/
// and the baseline. Usage: node src/poe2/build.mjs [Content.ggpk]
import { mkdir, writeFile, copyFile } from 'node:fs/promises';
import { openTables, root, read } from '../items/tables.mjs';
import { parseCsd } from '../stats/csd.mjs';
import { statNumber } from './hash.mjs';
import { buildItems } from './items.mjs';
import { buildStats, tradeNumber } from './stats.mjs';

const SNAPSHOT = 'tools/data-generator/snapshots/poe2-2026-12-28/';
const BASELINE = 'tools/data-generator/baseline-poe2/';
// Later files win: the general file has the wording of items.
const DESCRIPTIONS = ['advanced_mod', 'heist_equipment', 'leaguestone', 'expedition_relic', 'sanctum_relic', 'atlas', 'tablet', 'endgame_map', 'map', 'stat'];
const langs = ['en', 'ko'];
const lines = async path => (await read(path)).toString('utf8').trimEnd().split('\n').map(JSON.parse);
const list = async (lang, name) => JSON.parse(await read(`${SNAPSHOT}${lang}/${name}.json`)).result;

const db = await openTables(process.argv[2] ?? 'C:\\Daum Games\\Path of Exile2\\Content.ggpk', { poe2: true });
try {
  const tables = { en: {}, ko: {} };
  for (const name of ['BaseItemTypes', 'Words']) {
    for (const lang of langs) tables[lang][name] = await db.table(name, lang);
    const { en, ko } = { en: tables.en[name], ko: tables.ko[name] };
    if (en.length !== ko.length || en.some((row, i) => row.HASH32 !== ko[i].HASH32)) throw new Error(`${name}: languages do not match`);
  }
  for (const name of ['ItemClasses', 'ItemClassCategories', 'Mods', 'GoldModPrices', 'Stats']) tables.en[name] = await db.table(name);

  const descriptions = new Map();
  for (const file of DESCRIPTIONS) {
    const path = `data/statdescriptions/${file === 'stat' ? '' : `${file}_`}stat_descriptions.csd`;
    for (const description of parseCsd(await db.text(path), path).descriptions) descriptions.set(statNumber(description.stats), description);
  }

  // Modifiers that can be on a waystone or tablet and have a price in gold, so players can meet them.
  const mapStats = new Set();
  const priced = new Set(tables.en.GoldModPrices.map(row => row.Mod));
  tables.en.Mods.forEach((mod, i) => {
    if (!mod.Id.startsWith('Map') || !priced.has(i)) return;
    for (let n = 1; n <= 6; n++) if (mod[`Stat${n}`] != null) mapStats.add(tables.en.Stats[mod[`Stat${n}`]].Id);
  });
  const mapNumbers = new Set([...descriptions].filter(([, d]) => d.stats.some(id => mapStats.has(id))).map(([number]) => `stat_${number}`));

  // What the runes of an expedition can be combined into, for reading the list on the screen.
  const recipes = { en: await db.table('Expedition2Recipes'), ko: await db.table('Expedition2Recipes', 'ko') };
  const runes = await db.table('Expedition2Runes');
  // Two of them look alike. runes.py makes native/data/poe2/runes.png of the pictures.
  const pictures = [...new Set(runes.map(rune => rune.TomeArt))];
  await mkdir(`${root}tools/data-generator/out/runes`, { recursive: true });
  for (const [i, picture] of pictures.entries()) {
    const path = picture.toLowerCase().replace('art/', 'art/textures/interface/2d/').replace('/tome/', '/tome/4k/');
    await writeFile(`${root}tools/data-generator/out/runes/${i}.dds`, await db.file(`${path}.dds`));
  }
  const effects = await db.table('ArchnemesisMods');
  const mods = { en: tables.en.Mods, ko: await db.table('Mods', 'ko') };
  const named = pictures.map(picture => {
    const rune = runes.find(rune => rune.TomeArt === picture);
    // "<<ExpedRuneFire>><rgb(219,217,206)>{Fire Rune}", and below it what the rune does.
    const name = lang => /^<<\w+>><rgb\([\d,]+\)>\{([^}]+)\}/.exec(mods[lang][effects[rune.ArchnemesisMod].Mod].Name)[1];
    return JSON.stringify({ id: rune.Id, en: name('en'), ko: name('ko') });
  });
  await writeFile(`${root}native/data/poe2/runes.ndjson`, named.join('\n') + '\n');
  const combinations = new Set(recipes.en.map((recipe, i) => {
    const name = lang => (tables[lang].BaseItemTypes[recipe.Reward]?.Name ?? recipes[lang][i].Description).replace(/\[[^\]|]*\|([^\]]*)\]/g, '$1');
    // Only the trade site has prices of skill gems, and needs their level. 0: the game does not name one.
    const kind = tables.en.ItemClassCategories[tables.en.ItemClasses[tables.en.BaseItemTypes[recipe.Reward]?.ItemClass]?.ItemClassCategory]?.Id;
    const gem = ['Active Skill Gem', 'Support Skill Gem', 'MetaSkillGem'].includes(kind) ? { gem: recipe.RewardGemLevel } : {};
    return JSON.stringify({ en: name('en'), ko: name('ko'), slots: recipe.RuneCountRequired, count: recipe.RewardCount, ...gem,
      runes: recipe.Runes.map(rune => pictures.indexOf(runes[rune].TomeArt)) });
  }));
  await writeFile(`${root}native/data/poe2/combinations.ndjson`, [...combinations].join('\n') + '\n');
  console.log('combinations', combinations.size);

  const trade = {}, bulk = {}, report = {};
  for (const lang of langs) {
    trade[lang] = await list(lang, 'items');
    bulk[lang] = await list(lang, 'static');
  }
  const items = buildItems({ tables, trade, bulk });
  report.items = items.report;
  const english = new Map((await list('en', 'stats')).flatMap(g => g.entries).map(e => [e.id, e.text]));
  for (const lang of langs) {
    const entries = (await list(lang, 'stats')).flatMap(g => g.entries);
    const stats = buildStats({ baseline: await lines(`${BASELINE}${lang}/stats.ndjson`), trade: entries, english, descriptions, mapNumbers, language: lang });
    report[lang] = stats.report;
    const have = new Set(stats.rows.flatMap(r => r.stats ?? [r]).flatMap(s => Object.values(s.trade?.ids ?? {}).flat()));
    const lost = entries.filter(e => !have.has(e.id)), unknown = [...have].filter(id => !entries.some(e => e.id === id));
    if (lost.length || unknown.length) throw new Error(`${lang}: trade ids lost ${lost.length}, unknown ${unknown.length}`);
    const out = `${root}native/data/poe2/${lang}/`;
    await mkdir(out, { recursive: true });
    const save = (name, rows) => writeFile(out + name, rows.map(row => JSON.stringify(row)).join('\n') + '\n');
    await save('items.ndjson', items.output[lang]);
    await save('stats.ndjson', stats.rows);
    await copyFile(`${root}${BASELINE}${lang}/client_strings.js`, `${out}client_strings.js`);
    console.log(lang, { items: items.output[lang].length, stats: stats.rows.length, tradeIds: have.size }, Object.fromEntries(Object.entries(stats.report).map(([k, v]) => [k, v.length ?? v])));
  }
  console.log('items', Object.fromEntries(Object.entries(items.report).map(([k, v]) => [k, v.length])));
  if (!await db.ggpk.unchanged()) throw new Error('The game was patched while reading');
  await mkdir(`${root}tools/data-generator/out`, { recursive: true });
  await writeFile(`${root}tools/data-generator/out/poe2-report.json`, JSON.stringify({ ...report, sources: db.evidence }, null, 1));
} finally { await db.ggpk.close(); }
