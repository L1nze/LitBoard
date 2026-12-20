'use strict';

/* 生成和校验阶段 0 的 Rust 迁移协议基线，不修改 Electron 源码。 */

const fs = require('node:fs');
const path = require('node:path');

const ROOT = path.join(__dirname, '..');
const PRELOAD = path.join(ROOT, 'electron', 'preload.js');
const IPC_DIR = path.join(ROOT, 'electron', 'ipc');
const BASELINE = path.join(ROOT, 'docs', 'rust-migration', 'protocol-baseline.json');

function read(file) {
  return fs.readFileSync(file, 'utf8');
}

function sourceFiles() {
  return [path.join(ROOT, 'electron', 'main.js')]
    .concat(fs.readdirSync(IPC_DIR).filter((file) => file.endsWith('.js'))
      .map((file) => path.join(IPC_DIR, file)));
}

function eventFiles(directory = path.join(ROOT, 'electron')) {
  return fs.readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const file = path.join(directory, entry.name);
    if (entry.isDirectory()) return eventFiles(file);
    if (!entry.name.endsWith('.js') || entry.name === 'preload.js') return [];
    return file.includes(path.join('electron', 'smoke')) ? [] : [file];
  });
}

function matches(text, pattern) {
  return [...text.matchAll(pattern)].map((match) => match[1]);
}

function uniqueSorted(values) {
  return [...new Set(values)].sort();
}

function collectPreload() {
  const text = read(PRELOAD);
  return {
    invoke: uniqueSorted(matches(text, /ipcRenderer\.invoke\('([^']+)'/g)),
    send: uniqueSorted(matches(text, /ipcRenderer\.send\('([^']+)'/g)),
    subscribe: uniqueSorted(matches(text, /ipcRenderer\.on\('([^']+)'/g))
  };
}

function collectMain() {
  const out = { handlers: [], listeners: [], events: [] };
  sourceFiles().forEach((file) => {
    const text = read(file);
    const relative = path.relative(ROOT, file).replaceAll(path.sep, '/');
    matches(text, /(?:ctx\.handle|ipcMain\.handle)\('([^']+)'/g)
      .forEach((channel) => out.handlers.push({ channel, file: relative }));
    matches(text, /ipcMain\.on(?:ce)?\('([^']+)'/g)
      .forEach((channel) => out.listeners.push({ channel, file: relative }));
  });
  eventFiles().forEach((file) => {
    const relative = path.relative(ROOT, file).replaceAll(path.sep, '/');
    matches(read(file), /(?:\.send|notify|notifyProgress)\('([^']+)'/g)
      .forEach((event) => out.events.push({ event, file: relative }));
  });
  return out;
}

function channels(rows, key) {
  return uniqueSorted(rows.map((row) => row[key]));
}

function missing(left, right) {
  const known = new Set(right);
  return left.filter((value) => !known.has(value));
}

function duplicates(rows, key) {
  const seen = new Map();
  const out = [];
  rows.forEach((row) => {
    const value = row[key];
    if (seen.has(value)) out.push(value + ' @ ' + seen.get(value) + ' & ' + row.file);
    else seen.set(value, row.file);
  });
  return out;
}

/** 构建当前 Electron IPC 与生命周期事件的协议基线对象。 */
function buildBaseline() {
  const preload = collectPreload();
  const main = collectMain();
  const handlers = channels(main.handlers, 'channel');
  const mainListeners = channels(main.listeners, 'channel');
  return {
    schemaVersion: 1, protocolVersion: 1,
    sourceFiles: ['electron/preload.js', 'electron/main.js', 'electron/ipc/*.js'],
    counts: {
      invoke: preload.invoke.length, handlers: handlers.length,
      eventSubscriptions: preload.subscribe.length,
      rendererSend: preload.send.length, mainListeners: mainListeners.length
    },
    invokeChannels: preload.invoke, handlerChannels: handlers,
    eventSubscriptions: preload.subscribe, rendererSendChannels: preload.send,
    outboundEvents: channels(main.events, 'event'),
    parity: {
      invokeWithoutHandler: missing(preload.invoke, handlers),
      handlerWithoutInvoke: missing(handlers, preload.invoke),
      rendererSendWithoutListener: missing(preload.send, mainListeners),
      duplicateHandlers: duplicates(main.handlers, 'channel')
    }
  };
}

function writeBaseline(value) {
  fs.mkdirSync(path.dirname(BASELINE), { recursive: true });
  fs.writeFileSync(BASELINE, JSON.stringify(value, null, 2) + '\n', 'utf8');
}

function checkBaseline(value) {
  const expected = JSON.parse(read(BASELINE));
  const actual = JSON.stringify(value, null, 2);
  const saved = JSON.stringify(expected, null, 2);
  if (actual !== saved) throw new Error('protocol baseline is stale: run node scripts/rust-migration-baseline.js');
}

function main() {
  const value = buildBaseline();
  if (process.argv.includes('--check')) checkBaseline(value);
  else writeBaseline(value);
  console.log('Rust migration protocol baseline', value.counts);
}

if (require.main === module) main();

module.exports = { buildBaseline, baselinePath: BASELINE };
