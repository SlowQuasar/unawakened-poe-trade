// Tries the installer with another name and registration, for the current user and in a temporary
// folder, so that a real installation is not touched: node installer/test.mjs
import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { common, compile, makensis } from './package.mjs';

const NAME = 'Unawakened Installer Test';
const GUID = 'unawakened-installer-test';
const KEY = `HKCU\\Software\\${GUID}`;
const UNINSTALL_KEY = `HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\${GUID}`;
const folder = mkdtempSync(path.join(tmpdir(), 'unawakened installer '));
const setup = path.join(folder, 'new-version.exe');
const startMenu = path.join(process.env.APPDATA, 'Microsoft/Windows/Start Menu/Programs', `${NAME}.lnk`);

const query = (key, name) => /REG_\w+ +(.*?)\r?$/m.exec(spawnSync('reg', ['query', key, '/v', name], { encoding: 'utf8' }).stdout)?.[1];
const wait = ms => new Promise(done => setTimeout(done, ms));
/// /D= must be last and without quotes.
const run = (program, args) => spawnSync(program, [args], { windowsVerbatimArguments: true, timeout: 40000 }).status;
async function until(condition) {
  for (let i = 0; i < 50 && !condition(); i++) await wait(100);
  assert(condition(), condition.toString());
}
const desktop = path.join(execFileSync('powershell', ['-NoProfile', '-Command', '[Environment]::GetFolderPath("Desktop")'], { encoding: 'utf8' }).trim(), `${NAME}.lnk`);

/// A tiny program made of one NSIS section.
function stub(file, body) {
  const script = path.join(folder, 'stub.nsi');
  writeFileSync(script, `Unicode true\nRequestExecutionLevel user\nSilentInstall silent\nOutFile "${file}"\n!include FileFunc.nsh\n!include LogicLib.nsh\nSection\n${body}\nSectionEnd\n`);
  const { program, env } = makensis();
  execFileSync(program, ['/V1', script], { env, stdio: 'inherit' });
}

function clean() {
  for (const key of [KEY, UNINSTALL_KEY]) spawnSync('reg', ['delete', key, '/f']);
  for (const link of [startMenu, desktop]) rmSync(link, { force: true });
}

function electron(place, uninstaller) {
  mkdirSync(path.join(place, 'resources'), { recursive: true });
  writeFileSync(path.join(place, 'resources/app.asar'), '');
  copyFileSync(uninstaller, path.join(place, `Uninstall ${NAME}.exe`));
  execFileSync('reg', ['add', KEY, '/v', 'InstallLocation', '/d', place, '/f']);
  execFileSync('reg', ['add', UNINSTALL_KEY, '/v', 'DisplayVersion', '/d', '3.30.14', '/f']);
}

try {
  const program = path.join(folder, 'program.exe');
  // Notes that it ran, and stays for as many milliseconds as it is told.
  stub(program, 'FileOpen $0 "$EXEDIR\\ran" w\nFileClose $0\n${GetParameters} $1\n${If} $1 != ""\nSleep $1\nFileOpen $0 "$EXEDIR\\ended" w\nFileClose $0\n${EndIf}');
  const old = path.join(folder, 'old.exe');
  stub(old, `FileOpen $0 "${folder}\\arguments" w\nFileWrite $0 $CMDLINE\nFileClose $0\nReadRegStr $1 HKCU "Software\\${GUID}" InstallLocation\nRMDir /r "$1\\resources"\nDelete "$DESKTOP\\${NAME}.lnk"`);
  const failing = path.join(folder, 'failing.exe');
  stub(failing, 'SetErrorLevel 2');
  writeFileSync(path.join(folder, 'notices.txt'), 'notices');
  compile({ ...common, TEST: '1', NAME, GUID, VERSION: '9.9.9', OUT: setup, PROGRAM: program, NOTICES: path.join(folder, 'notices.txt') });
  clean();

  const first = path.join(folder, 'first place');
  const exe = path.join(first, `${NAME}.exe`);
  assert.equal(run(setup, `/S /D=${first}`), 0);
  assert.deepEqual(readdirSync(first).sort(), ['LICENSE.txt', 'THIRD_PARTY_NOTICES.txt', `Uninstall ${NAME}.exe`, `${NAME}.exe`].sort());
  assert.equal(query(KEY, 'InstallLocation'), first);
  assert.equal(query(UNINSTALL_KEY, 'DisplayName'), NAME);
  assert(existsSync(startMenu) && existsSync(desktop));
  console.log('ok: new installation');

  let running = spawn(exe, ['60000']);
  await until(() => existsSync(path.join(first, 'ran')));
  assert.equal(run(setup, '/S'), 0);
  assert(!existsSync(path.join(first, 'ended')));
  console.log('ok: closes a running program and finds its folder again');

  running = spawn(exe, ['2500']);
  await wait(300);
  rmSync(desktop);
  assert.equal(run(setup, '--updated /S --force-run'), 0);
  assert(existsSync(path.join(first, 'ended')), 'the program was allowed to end by itself');
  assert(!existsSync(desktop), 'a deleted icon stays deleted');
  console.log('ok: an update waits for the program');

  // The updater's leftover, and a file of somebody else.
  writeFileSync(path.join(first, `${NAME}.old`), '');
  writeFileSync(path.join(first, 'mine.txt'), '');
  // It continues as a copy of itself, to be able to delete its own file.
  assert.equal(run(path.join(first, `Uninstall ${NAME}.exe`), '/S'), 0);
  await until(() => !existsSync(path.join(first, `Uninstall ${NAME}.exe`)) && !query(KEY, 'InstallLocation'));
  assert.deepEqual(readdirSync(first).sort(), ['ended', 'mine.txt', 'ran']);
  assert(!query(KEY, 'InstallLocation') && !query(UNINSTALL_KEY, 'DisplayName') && !existsSync(startMenu));
  console.log('ok: removal leaves other files');

  const place = path.join(folder, 'electron version');
  electron(place, old);
  writeFileSync(desktop, '');
  assert.equal(run(setup, '--updated /S --force-run'), 0);
  const used = readFileSync(path.join(folder, 'arguments'), 'utf8');
  assert.match(used, /\/S \/KEEP_APP_DATA \/currentuser --updated/);
  assert(!existsSync(path.join(place, 'resources')) && existsSync(path.join(place, `${NAME}.exe`)) && existsSync(desktop));
  assert.equal(query(UNINSTALL_KEY, 'DisplayVersion'), undefined);
  await until(() => existsSync(path.join(place, 'ran')));
  console.log('ok: takes the place of an Electron version and starts');

  clean();
  const stuck = path.join(folder, 'stuck');
  electron(stuck, failing);
  assert.equal(run(setup, '--updated /S'), 2);
  assert(!existsSync(path.join(stuck, `${NAME}.exe`)) && existsSync(path.join(stuck, 'resources/app.asar')));
  console.log('ok: stops when the old version cannot be removed');
} finally {
  clean();
  await wait(500);
  rmSync(folder, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 });
}
