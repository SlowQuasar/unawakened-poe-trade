const clean = text => text?.replace(/\[([^\]|]+)\|([^\]]+)\]/g, '$2');
const compare = (a, b) => a < b ? -1 : a > b ? 1 : 0;
// The trade site writes these differently from the game. Its name is the `refName`, for searching.
const RENAMED = { "Sekhema's Resolve": "Sekhema's Resolve Fire", 'The Road Warrior': 'The Immortan', 'Byrnabas': 'Brynabas', 'Splinter of Lorrata': 'Splinter of Loratta' };

// Only what the app reads: names, category, base of a unique and the exchange tag.
export function buildItems({ tables, trade, bulk }) {
  const { en, ko } = tables;
  const bases = new Map(), words = new Map();
  en.BaseItemTypes.forEach((base, i) => {
    const name = clean(base.Name);
    if (!name) return;
    if (!bases.has(name)) bases.set(name, []);
    bases.get(name).push({ ko: clean(ko.BaseItemTypes[i].Name), category: en.ItemClassCategories[en.ItemClasses[base.ItemClass]?.ItemClassCategory]?.Id, id: base.Id });
  });
  en.Words.forEach((word, i) => {
    const shown = { en: clean(word.Text2 || word.Text), ko: clean(ko.Words[i].Text2 || ko.Words[i].Text) };
    for (const name of new Set([clean(word.Text), clean(word.Text2)])) {
      if (name && !words.has(name)) words.set(name, shown);
    }
  });
  const korean = new Set(trade.ko.flatMap(g => g.entries.flatMap(e => [e.type, e.name])));
  const tags = new Map(bulk.en.flatMap(g => g.entries).filter(e => e.id && e.text).map(e => [e.text, e.id]));
  const rows = new Map(), report = { missing: [], unconfirmed: [], severalBases: [] };
  for (const group of trade.en) {
    for (const entry of group.entries) {
      const candidates = bases.get(entry.type) ?? [];
      // Same English name, several rows: the one whose Korean name is on sale is the real one.
      const base = candidates.find(c => korean.has(c.ko)) ?? candidates[0];
      if (!base) { report.missing.push(entry.type); continue; }
      let row;
      if (entry.flags?.unique) {
        const names = words.get(RENAMED[entry.name] ?? entry.name);
        if (!names?.ko) { report.missing.push(entry.name); continue; }
        if (!korean.has(names.ko)) report.unconfirmed.push([entry.name, names.ko]);
        row = { refName: entry.name, names, namespace: 'UNIQUE', unique: { base: entry.type } };
      } else {
        if (!korean.has(base.ko)) report.unconfirmed.push([entry.type, base.ko]);
        if (new Set(candidates.map(c => c.ko)).size > 1) report.severalBases.push([entry.type, candidates.map(c => c.ko)]);
        const gem = group.id === 'gem' && !entry.type.startsWith('Uncut');
        row = { refName: entry.type, names: { en: entry.type, ko: base.ko }, namespace: gem ? 'GEM' : 'ITEM', craftable: { category: base.category } };
        if (tags.has(entry.type)) row.tradeTag = tags.get(entry.type);
      }
      // Older versions of a unique are listed again.
      rows.set([row.namespace, row.refName, row.unique?.base].join('\0'), row);
    }
  }
  const sorted = [...rows.values()].sort((a, b) => compare(a.namespace, b.namespace) || compare(a.refName, b.refName) || compare(a.unique?.base ?? '', b.unique?.base ?? ''));
  const output = {};
  for (const lang of ['en', 'ko']) output[lang] = sorted.map(({ names, ...row }) => ({ name: names[lang], ...row }));
  return { output, report };
}
