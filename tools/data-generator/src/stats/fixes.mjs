/// What the game prints differently from its own descriptions. Changes the rows in place.
export function applyFixes(rows) {
  for (const stat of rows.flatMap(row => row.stats ?? [row])) {
    const ranged = stat.matchers.findIndex(m => m.string.includes('#'));
    stat.matchers.forEach((matcher, index) => {
      // Since 3.30 a range of names is printed as "(...)": "all Arc(...) Gems".
      if (matcher.advanced) matcher.advanced = matcher.advanced.replace(/\([^()#]*[^()#\d.+\s-][^()#]*-[^()#]+\)/g, '(...)');
      // A fixed wording ahead of the one with the number would label every roll, unless it has a value.
      if (index < ranged && stat.ref.includes('#') && matcher.value === undefined && !matcher.string.includes('#')) matcher.value = fixedValue(stat.ref, matcher.string);
    });
  }
  return rows;
}

/// "Always Freezes" is a chance of 100%. Otherwise the number in the text counts, or one: "an additional".
export function fixedValue(ref, text) {
  if (/#%/.test(ref)) return 100;
  return Number(/\d+/.exec(text)?.[0] ?? 1);
}
