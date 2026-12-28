// Makes the files of a release in native/dist: the installer, the program for the built-in updater
// and its manifest. Nothing is published.
//   node installer/package.mjs [--electron-update]
// --electron-update also writes latest.yml, with which installed Electron versions move to this one.
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { notices } from './notices.mjs';

const native = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const root = path.dirname(native);
const dist = path.join(native, 'dist');

/// NSIS as electron-builder downloads it, or the one of NSIS_DIR.
export function makensis() {
  const cache = path.join(process.env.LOCALAPPDATA, 'electron-builder/Cache/nsis');
  const folders = process.env.NSIS_DIR ? [process.env.NSIS_DIR]
    : existsSync(cache) ? readdirSync(cache).filter(name => /^nsis-\d/.test(name)).map(name => path.join(cache, name)) : [];
  for (const folder of folders) {
    const program = [path.join(folder, 'Bin/makensis.exe'), path.join(folder, 'makensis.exe')].find(existsSync);
    if (program) return { program, env: { ...process.env, NSISDIR: folder } };
  }
  throw new Error('NSIS not found: set NSIS_DIR to its folder');
}

export function compile(defines) {
  const { program, env } = makensis();
  const flags = Object.entries(defines).map(([name, value]) => `/D${name}=${value}`);
  execFileSync(program, ['/V2', '/WX', '/INPUTCHARSET', 'UTF8', ...flags, path.join(native, 'installer/setup.nsi')], { env, stdio: 'inherit' });
}

export const common = {
  ICON: path.join(root, 'main/build/icons/icon.ico'),
  LICENSE: path.join(root, 'LICENSE')
};

function main() {
  const version = /^version = "(\d+\.\d+\.\d+)"$/m.exec(readFileSync(path.join(native, 'app/Cargo.toml'), 'utf8'))[1];
  const electron = JSON.parse(readFileSync(path.join(root, 'main/package.json'), 'utf8')).version;
  const forElectron = process.argv.includes('--electron-update');
  const newer = version.localeCompare(electron, 'en', { numeric: true }) > 0;
  if (forElectron && !newer) throw new Error(`Electron versions only update to something above ${electron}, this is ${version}`);

  const target = path.join(native, 'target-rel');
  // The program keeps the places of its sources for messages; those would show the user's name.
  const cargoHome = process.env.CARGO_HOME ?? path.join(homedir(), '.cargo');
  // With its own C runtime it also starts where the Visual C++ package is not installed.
  const flags = ['-Ctarget-feature=+crt-static', `--remap-path-prefix=${cargoHome}=cargo`, `--remap-path-prefix=${root}=.`].join('\x1f');
  execFileSync('cargo', ['build', '--release', '-p', 'unawakened-native', '--features', 'admin'],
    { cwd: native, stdio: 'inherit', env: { ...process.env, CARGO_TARGET_DIR: target, CARGO_ENCODED_RUSTFLAGS: flags } });
  const built = path.join(target, 'release/unawakened-native.exe');
  if (readFileSync(built).includes(path.basename(homedir()))) throw new Error('The program contains the name of the user folder');
  if (/vcruntime\d+\.dll/i.test(readFileSync(built, 'latin1'))) throw new Error('The program needs the Visual C++ package');

  rmSync(dist, { recursive: true, force: true });
  mkdirSync(dist);
  const file = `Unawakened-PoE-Trade-${version}.exe`;
  const setup = `Unawakened-PoE-Trade-Setup-${version}.exe`;
  copyFileSync(built, path.join(dist, file));
  const { text, count, missing } = notices(native);
  writeFileSync(path.join(dist, 'THIRD_PARTY_NOTICES.txt'), '\ufeff' + text);
  console.log(`notices: ${count} crates, without a license file: ${missing.join(', ') || 'none'}`);
  compile({ ...common, VERSION: version, OUT: path.join(dist, setup), PROGRAM: path.join(dist, file), NOTICES: path.join(dist, 'THIRD_PARTY_NOTICES.txt') });

  const hash = (name, kind, encoding) => createHash(kind).update(readFileSync(path.join(dist, name))).digest(encoding);
  const size = name => statSync(path.join(dist, name)).size;
  writeFileSync(path.join(dist, 'native.json'), JSON.stringify({ version, file, size: size(file), sha256: hash(file, 'sha256', 'hex') }, null, 2) + '\n');
  if (forElectron) {
    const sha512 = hash(setup, 'sha512', 'base64');
    writeFileSync(path.join(dist, 'latest.yml'), `version: ${version}
files:
  - url: ${setup}
    sha512: ${sha512}
    size: ${size(setup)}
    isAdminRightsRequired: true
path: ${setup}
sha512: ${sha512}
releaseDate: '${new Date().toISOString()}'
`);
  }
  for (const name of readdirSync(dist)) console.log(`${(size(name) / 1048576).toFixed(2).padStart(7)} MB  ${name}`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main();
