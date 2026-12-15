import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

process.env.TZ = 'UTC';
const root = fileURLToPath(new URL('../../', import.meta.url));
const tsRoot = process.env.AB_TS_ROOT || root;
const { renderModelTable } = await import(pathToFileURL(resolve(tsRoot, 'packages/core/dist/modelTable.js')));
const { setModelScore } = await import(pathToFileURL(resolve(tsRoot, 'packages/core/dist/modelScores.js')));
const RealDate = globalThis.Date;
const fixed = RealDate.parse('2026-09-07T10:00:00Z');
globalThis.Date = class extends RealDate {
  constructor(...args) { super(...(args.length ? args : [fixed])); }
  static now() { return fixed; }
};

const out = new URL('../../crates/core/tests/golden/models/', import.meta.url);
const usage = {
  claude: {
    cli: 'claude', planName: 'max 5x', fetchedAt: Date.now() - 125_000, status: 'ok',
    windows: [{ id: 'session', usedPercent: 12.3, resetsAt: Date.parse('2026-09-07T13:15:00Z') }],
  },
  agy: {
    cli: 'agy', planName: null, fetchedAt: Date.now(), status: 'ok', windows: [],
    groups: [
      { id: 'gemini', windows: [{ id: 'session', usedPercent: 42, resetsAt: null }] },
      { id: '3p', windows: [{ id: 'weekly', usedPercent: 1, resetsAt: Date.parse('2026-09-14T10:00:00Z') }] },
    ],
  },
};
const scores = {
  '한글': { coding: 0, agent: 16, priceIn: 0.5, priceOut: 4, checkedAt: '2026-09-06', note: '한글 비고' },
  'latin': { reasoning: 89, checkedAt: '2026-09-07', note: '다른 비고' },
};
const tiers = { '한글': 'frontier', 'third': 'off' };
const row = (name, efforts = []) => ({ name, efforts, aliases: [] });
const sections = [
  { harness: 'claude', rows: [row('한글', ['low', 'high']), row('latin'), row('third')] },
  { harness: 'codex', rows: [row('한글')] },
  { harness: 'agy', error: '모델 목록이 비어 있다' },
];
const context = { usage, scores, tiers, now: Date.now() };
const table = {
  harnesses: sections.map(({ harness, rows, error }) => ({
    harness, usage: usage[harness], error,
    models: (rows ?? []).map(({ name, efforts }) => ({ id: name, tier: tiers[name], score: scores[name], efforts })),
  })),
};
await writeFile(new URL('table-input.json', out), JSON.stringify({ table, now: Date.now() }, null, 2) + '\n');
await writeFile(new URL('table.txt', out), renderModelTable(sections, context));

const base = new Date().toISOString().slice(0, 10);
const next = new Date(Date.now() + 86_400_000).toISOString().slice(0, 10);
const patches = [
  { today: base, patch: { id: '한글', coding: 0, note: '예전 비고', tier: 'frontier' } },
  { today: base, patch: { id: 'latin', reasoning: 89 } },
  { today: next, patch: { id: 'latin', tier: 'light' } },
  { today: next, patch: { id: '한글', priceIn: 0.5, priceOut: 4, note: '' } },
];
const temp = await mkdtemp(join(tmpdir(), 'ab-model-scores-'));
try {
  for (const entry of patches) {
    const { id, ...patch } = entry.patch;
    entry.confirmation = await setModelScore(temp, id, patch, entry.today);
  }
  await writeFile(new URL('score-patches.json', out), JSON.stringify(patches, null, 2) + '\n');
  await writeFile(new URL('model-scores.json', out), await readFile(join(temp, 'model-scores.json')));
} finally {
  await rm(temp, { recursive: true, force: true });
}
