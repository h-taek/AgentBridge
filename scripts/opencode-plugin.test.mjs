// opencode 플러그인(crates/core/src/install/opencode/)의 동작 시험. 채울 자리는 설치 때 core가 채우는 값의 모양으로 채운다.
import assert from 'node:assert/strict';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { test } from 'node:test';

const src = resolve(fileURLToPath(new URL('../crates/core/src/install/opencode', import.meta.url)));

async function load(name, dir, values) {
  let body = readFileSync(join(src, name), 'utf8');
  for (const [key, value] of Object.entries(values)) body = body.replace(`__${key}__`, JSON.stringify(value));
  const file = join(dir, name.replace('.js', '.mjs'));
  writeFileSync(file, body);
  return (await import(pathToFileURL(file).href)).default;
}

async function server() {
  const dir = mkdtempSync(join(tmpdir(), 'erg-oc-'));
  const tabs = join(dir, 'tabs');
  mkdirSync(tabs);
  writeFileSync(join(dir, 'ins.md'), '지시문');
  writeFileSync(join(tabs, 'ses_tab'), join(dir, 'ins.md'));
  const plugin = await load('server.js', dir, {
    TABS: tabs,
    RUN: '/h/ergane/bin/ergane',
    UNSAFE: '[`$<>]',
    REFINE_PREFIX: 'ses_ergrefine',
    REFINE_SYSTEM: '요약만',
  });
  const hooks = {};
  const hook = (name, fn) => void (hooks[name] = fn);
  await plugin.setup({ session: { hook }, permission: { hook } });
  return hooks;
}

// 잡는 결함: 우리 CLI와 섞은 남의 명령이나 셸 치환이 승인 없이 돈다. Ergane 밖의 대화까지 승인한다.
test('승인 훅은 Ergane 대화에서 우리 CLI만 허용한다', async () => {
  const { evaluate } = await server();
  const effect = (resources, sessionID = 'ses_tab') => {
    const event = { sessionID, action: 'shell', effect: 'ask', resources };
    evaluate(event);
    return event.effect;
  };
  const run = '/h/ergane/bin/ergane';
  assert.equal(effect([`${run} turns --last 5`]), 'allow');
  assert.equal(effect([`${run} context`, 'rm -rf x']), 'ask');
  assert.equal(effect([`${run} agent start --prompt "$(cat x)"`]), 'ask');
  assert.equal(effect([`${run}-evil`]), 'ask');
  assert.equal(effect([`${run} context`], 'ses_other'), 'ask');
});

// 잡는 결함: 요약에 코딩용 시스템 프롬프트와 도구가 딸려 가거나, Ergane 밖의 대화에 우리 지시문이 붙는다.
test('지시문은 연결된 대화에만 붙고 요약용 대화는 비운다', async () => {
  const { context } = await server();
  const run = (sessionID) => {
    const event = { sessionID, system: [{ type: 'text', text: '기본' }], tools: { shell: {}, edit: {} } };
    context(event);
    return [event.system.map((s) => s.text), Object.keys(event.tools)];
  };
  assert.deepEqual(run('ses_tab'), [['기본', '지시문'], ['shell', 'edit']]);
  assert.deepEqual(run('ses_other'), [['기본'], ['shell', 'edit']]);
  assert.deepEqual(run('ses_ergrefine1'), [['요약만'], []]);
});

// 잡는 결함: 턴 도중 다른 대화로 옮기면 앞 대화의 종료가 core에 가지 않아 탭이 도는 채로 남는다. 다른 탭의 턴을 자기 것으로 알린다.
test('화면 플러그인은 자기가 시작을 알린 턴의 종료만 순서대로 알린다', async (t) => {
  const env = { ...process.env };
  t.after(() => void (process.env = env));
  delete process.env.ERGANE_WS_SESSION;
  const dir = mkdtempSync(join(tmpdir(), 'erg-oc-'));
  const log = join(dir, 'log');
  const cli = join(dir, 'cli');
  writeFileSync(cli, `#!/bin/sh\nread -r line\necho "$5 $line" >> '${log}'\n`);
  chmodSync(cli, 0o755);
  const tabs = join(dir, 'tabs');
  const plugin = await load('tui.js', dir, { TABS: tabs, CLI: cli });
  let view = 'ses_a';
  const on = {};
  const ctx = {
    ui: { router: { current: () => ({ sessionID: view }) } },
    data: { on: (name, fn) => ((on[name] = fn), () => {}) },
  };
  assert.equal(plugin.setup(ctx), undefined, 'Ergane 밖의 화면에서는 아무것도 하지 않는다');
  Object.assign(process.env, { ERGANE_WS_SESSION: 's1', ERGANE_WS_DIR: '/w' });
  const stop = plugin.setup(ctx);
  t.after(stop);
  assert.equal(readFileSync(join(tabs, 'ses_a'), 'utf8'), '/w/sessions/s1/ergane-instructions.md');

  const fire = (kind, sessionID) => on[`session.execution.${kind}`]({ data: { sessionID } });
  fire('started', 'ses_a');
  fire('started', 'ses_far');
  fire('succeeded', 'ses_far');
  view = 'ses_b';
  fire('interrupted', 'ses_a');
  for (let i = 0; i < 100 && (!existsSync(log) || readFileSync(log, 'utf8').split('\n').length < 3); i++)
    await new Promise((r) => setTimeout(r, 50));
  assert.deepEqual(readFileSync(log, 'utf8').trim().split('\n'), [
    'session.execution.started {"session_id":"ses_a"}',
    'session.execution.interrupted {"session_id":"ses_a"}',
  ]);
  stop();
  assert.equal(existsSync(join(tabs, 'ses_a')), false);
});
