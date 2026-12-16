import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';

const PATH = fileURLToPath(new URL('../../extension/lib/setup.js', import.meta.url));
const ctx = vm.createContext({});
ctx.globalThis = ctx;
vm.runInContext(fs.readFileSync(PATH, 'utf8'), ctx, { filename: PATH });
const { nextStep } = vm.runInContext('GeBridgeSetup', ctx);

const ready = {
  serverUp: true,
  wsConnected: true,
  geminiTabs: 1,
  homeUrl: 'https://vertexaisearch.cloud.google/us/home/cid/x?csesidx=1',
  scannedModels: [{ id: 'gemini-3.5-flash' }],
  host: '127.0.0.1:8787'
};

test('nextStep walks the first-run steps in order', () => {
  const cases = [
    [{}, 1, 'pingSrvBtn', /Start the ge-bridge server/],
    [{ ...ready, serverUp: false }, 1, 'pingSrvBtn', /Start/],
    [{ ...ready, wsConnected: false }, 1, 'pingSrvBtn', /Pairing/],
    [{ ...ready, geminiTabs: 0 }, 2, 'openBtn', /Open Gemini Enterprise/],
    [{ ...ready, homeUrl: '' }, 2, 'openBtn', /home page/],
    [{ ...ready, scannedModels: [] }, 3, 'scanBtn', /Scan/],
    [{ ...ready, scannedModels: undefined }, 3, 'scanBtn', /Scan/],
    [ready, 4, '', /Ready/]
  ];
  for (const [state, step, action, title] of cases) {
    const r = nextStep(state);
    assert.equal(r.step, step, JSON.stringify(state));
    assert.equal(r.action, action, JSON.stringify(state));
    assert.match(r.title, title);
    assert.equal(r.total, 4);
  }
});

test('nextStep shows the pairing hint the background found, and the base URLs when ready', () => {
  assert.equal(nextStep({ serverUp: true, lastHint: 'check the port' }).detail, 'check the port');
  const done = nextStep({ ...ready, host: '127.0.0.1:9000' });
  assert.equal(done.done, true);
  assert.match(done.detail, /http:\/\/127\.0\.0\.1:9000\/v1/);
  assert.match(done.detail, /1 models scanned/);
});
