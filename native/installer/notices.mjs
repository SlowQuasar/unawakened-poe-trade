// THIRD_PARTY_NOTICES.txt of the native version: every crate in the program, and the item data.
import { execFileSync } from 'node:child_process';
import { readFileSync, readdirSync } from 'node:fs';
import path from 'node:path';

const LICENSE = /^(licen[cs]e|copying|notice|unlicense)([-_.].*)?$/i;

// The terms of the MIT license, for crates that name it without including the text.
const MIT = readFileSync(path.join(import.meta.dirname, '../../LICENSE'), 'utf8').replace(/^[\s\S]*?(?=Permission is hereby granted)/, '').trim();

function licenseTexts(folder) {
  const files = readdirSync(folder, { withFileTypes: true }).filter(f => f.isFile() && LICENSE.test(f.name));
  return files.map(f => readFileSync(path.join(folder, f.name), 'utf8').trim());
}

export function notices(native) {
  const cargo = args => execFileSync('cargo', args, { cwd: native, encoding: 'utf8', maxBuffer: 1 << 28 });
  const target = 'x86_64-pc-windows-msvc';
  const used = new Set(cargo(['tree', '-p', 'unawakened-native', '--target', target, '-e', 'normal', '--prefix', 'none', '-f', '{p}'])
    .split('\n').map(line => line.trim().split(' ').slice(0, 2).join(' ')).filter(Boolean));
  const { packages } = JSON.parse(cargo(['metadata', '--format-version', '1', '--filter-platform', target]));
  const parts = [
    'Unawakened PoE Trade - third-party notices',
    'This application includes the following third-party software and data.'
  ];
  const add = (title, texts) => parts.push('-'.repeat(78), title, '-'.repeat(78), ...texts);
  const root = path.resolve(native, '..');
  add('PoE2 modifier data, from Exiled Exchange 2 (MIT)', [readFileSync(path.join(root, 'tools/data-generator/baseline-poe2/LICENSE'), 'utf8').trim()]);
  // Linked in by webview2-com-sys, which does not include its license.
  add('Microsoft Edge WebView2 SDK, the loader (BSD-3-Clause)', [readFileSync(path.join(import.meta.dirname, 'licenses/webview2.txt'), 'utf8').trim()]);
  const missing = [];
  let count = 0;
  // The same text is printed once; most crates of one project share it.
  const printed = new Map();
  for (const p of packages.sort((a, b) => a.name.localeCompare(b.name))) {
    if (!p.source || !used.has(`${p.name} v${p.version}`)) continue;
    count++;
    const title = `${p.name} ${p.version} (${p.license ?? 'see below'})`;
    const texts = licenseTexts(path.dirname(p.manifest_path));
    if (!texts.length) {
      missing.push(title);
      if (!/\bMIT\b/.test(p.license)) throw new Error(`No license text for ${title}`);
      texts.push(`${p.repository ?? ''}\n\nCopyright (c) ${p.authors.join(', ') || `the ${p.name} authors`}\n\n${MIT}`);
    }
    add(title, texts.map(text => {
      if (printed.has(text)) return `Same license text as ${printed.get(text)}.`;
      printed.set(text, title);
      return text;
    }));
  }
  return { text: parts.join('\n\n').replace(/\r?\n/g, '\r\n') + '\r\n', count, missing };
}
