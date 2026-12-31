// 설정 — 옛 VS Code 설정은 settings.migrate로 한 번 옮기고, 매니페스트에는 화면 동작 설정만 남는다.
import { strict as assert } from 'assert';
import { readFileSync } from 'fs';
import { join } from 'path';
import { globalConfigValues } from './stubs/vscode';
import * as vscode from 'vscode';
import { migrateLegacySettings, moveViewSettings, readLegacySettings, openSettingsFile } from '../src/settings/config';
import { fakeCore } from './fakeCoreApi';

describe('settings/config — 옛 설정 옮기기', () => {
  afterEach(() => { for (const k of Object.keys(globalConfigValues)) delete globalConfigValues[k]; });

  it('사용자 전역에 값이 있는 옛 키만 settings.json 키로 모은다', () => {
    globalConfigValues['agentbridge.refine.policy'] = 'fixed';
    globalConfigValues['agentbridge.launchArgs.claude'] = ['--remote-control'];
    globalConfigValues['agentbridge.board.cardSize'] = 'large'; // 화면 동작 설정은 옮기지 않는다
    assert.deepEqual(readLegacySettings(), { 'refine.policy': 'fixed', 'launchArgs.claude': ['--remote-control'] });
  });

  it('값이 있으면 settings.migrate로 보내고, 없으면 보내지 않는다', async () => {
    const core = fakeCore({ 'settings.migrate': () => ({ written: true }) });
    assert.equal(await migrateLegacySettings(core.api), false);
    assert.equal(core.calls.length, 0);
    globalConfigValues['agentbridge.memory.maxArchiveSnapshots'] = 20;
    assert.equal(await migrateLegacySettings(core.api), true);
    assert.deepEqual(core.calls[0], { method: 'settings.migrate', params: { values: { 'memory.maxArchiveSnapshots': 20 } } });
  });

  // 잡는 결함: 이름이 바뀐 뒤 사용자가 바꿔 둔 화면 설정이 기본값으로 돌아가거나, 새로 정한 값을 옛 값으로 덮는다.
  it('옛 이름의 화면 설정을 한 번만 새 키로 옮기고, 새 키에 있는 값은 덮지 않는다', async () => {
    globalConfigValues['agentbridge.board.cardSize'] = 'large';
    globalConfigValues['agentbridge.session.confirmClose'] = false;
    globalConfigValues['ergane.session.confirmClose'] = true;
    const kept = new Map<string, unknown>();
    const state = {
      keys: () => [...kept.keys()],
      get: (k: string) => kept.get(k),
      update: async (k: string, v: unknown) => void kept.set(k, v),
    } as vscode.Memento;
    await moveViewSettings(state);
    assert.equal(globalConfigValues['ergane.board.cardSize'], 'large');
    assert.equal(globalConfigValues['ergane.session.confirmClose'], true);

    delete globalConfigValues['ergane.board.cardSize']; // 사용자가 기본값으로 되돌렸다
    await moveViewSettings(state);
    assert.equal(globalConfigValues['ergane.board.cardSize'], undefined);
  });
});

describe('매니페스트(루트 package.json)', () => {
  const manifest = JSON.parse(readFileSync(join(__dirname, '..', '..', '..', 'package.json'), 'utf8')) as {
    contributes: {
      configuration: { properties: Record<string, unknown> };
      jsonValidation: Array<{ fileMatch: string[]; url: string }>;
      commands: Array<{ command: string }>;
    };
  };

  it('설정 키는 화면 동작 둘과 설정 파일을 여는 항목뿐이다 — 옛 core 동작 설정 키가 없다', () => {
    assert.deepEqual(Object.keys(manifest.contributes.configuration.properties).sort(), [
      'ergane.board.cardSize',
      'ergane.session.confirmClose',
      'ergane.settingsFile',
    ]);
  });

  it('settings.json에 core의 JSON Schema를 건다', () => {
    assert.deepEqual(manifest.contributes.jsonValidation, [
      { fileMatch: ['**/ergane/settings.json', '**/ergane/dev/settings.json'], url: './schemas/settings.schema.json' },
    ]);
  });

  it('설정 열기 명령이 있다', () => {
    assert.ok(manifest.contributes.commands.some((c) => c.command === 'ergane.openSettings'));
  });
});

describe('settings/config — openSettingsFile', () => {
  const cmds = vscode.commands as unknown as { executeCommand: (...a: unknown[]) => Promise<unknown> };
  const real = cmds.executeCommand;
  let calls: Array<{ cmd: unknown; uri: { scheme: string; fsPath: string } }>;
  beforeEach(() => {
    calls = [];
    cmds.executeCommand = async (cmd, uri) => { calls.push({ cmd, uri: uri as never }); return undefined; };
  });
  afterEach(() => { cmds.executeCommand = real; });

  it('파일이 있으면 그대로 연다', async () => {
    await openSettingsFile('/h/ergane/settings.json', () => true);
    assert.equal(calls[0].uri.scheme, 'file');
  });

  it('파일이 아직 없으면 같은 경로의 untitled 문서로 열어(저장하면 그 자리에 생김) 파일을 미리 만들지 않는다', async () => {
    await openSettingsFile('/h/ergane/settings.json', (p) => p === '/h/ergane');
    assert.equal(calls[0].cmd, 'vscode.open');
    assert.equal(calls[0].uri.scheme, 'untitled');
    assert.equal(calls[0].uri.fsPath, '/h/ergane/settings.json');
  });

  // 잡는 결함: 옛 창을 기다리는 동안 연 설정을 저장하면 저장 루트가 생겨 core가 AgentBridge 데이터를 옮기지 않는다.
  it('저장 루트가 아직 없으면 열지 않는다', async () => {
    await openSettingsFile('/h/ergane/settings.json', () => false);
    assert.equal(calls.length, 0);
  });
});
