import { readFile, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = fileURLToPath(new URL('../../', import.meta.url));
const tsRoot = process.env.AB_TS_ROOT || root;
const { normalizeUsage } = await import(pathToFileURL(resolve(tsRoot, 'packages/core/dist/usage/normalize.js')));
const RealDate = globalThis.Date;
const fixed = RealDate.parse('2026-09-07T10:00:00Z');
globalThis.Date = class extends RealDate {
  constructor(...args) { super(...(args.length ? args : [fixed])); }
  static now() { return fixed; }
};

const cases = [];
function add(name, cli, input) {
  cases.push({ name, input, expected: normalizeUsage(cli, input, Date.now()) });
}
for (const cli of ['claude', 'codex', 'agy']) {
  const fixture = new URL(`../../apps/extension/test/fixtures/usage/${cli}.json`, import.meta.url);
  add(cli, cli, JSON.parse(await readFile(fixture, 'utf8')));
}
add('codex-weekly-primary', 'codex', {
  plan_type: 'pro',
  rate_limit: {
    primary_window: { limit_window_seconds: 604800, used_percent: 99.96 },
    secondary_window: { limit_window_seconds: 3600, used_percent: 5 },
  },
});
add('codex-duration-missing', 'codex', {
  rate_limit: {
    primary_window: { used_percent: -3, reset_at: 1788781052 },
    secondary_window: { used_percent: 19.27 },
  },
});
add('agy-third-party-only', 'agy', {
  groups: [{ buckets: [{ bucketId: '3p-5h', remainingFraction: 0.33 }] }],
});
add('agy-unsupported', 'agy', null);

await writeFile(new URL('../../crates/core/tests/golden/usage/normalize.json', import.meta.url),
  JSON.stringify(cases, null, 2) + '\n');
