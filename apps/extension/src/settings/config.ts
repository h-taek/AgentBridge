import * as vscode from 'vscode';
import { existsSync } from 'fs';
import { dirname } from 'path';
import type { SettingsPatch } from '@ergane/ui/protocol';
import type { CoreApi } from '../core/coreApi';

// 익스텐션에 남은 VS Code 설정은 화면 동작 둘뿐이다(spec/03 13.2절). core 동작 설정은 core의
// ~/ergane/settings.json이 정본이다. 여기는 옛 VS Code 설정 값을 그쪽으로 한 번 옮기는 길만 둔다.

/** 이 익스텐션의 옛 이름이 쓰던 설정 묶음(spec/03 12.3절). */
const OLD_SECTION = 'agentbridge';

/** 옛 키 → settings.json 키. 매니페스트에서는 빠졌지만 사용자 settings.json에 값이 남아 있을 수 있다. */
const LEGACY_KEYS = [
  'refine.policy',
  'refine.priorityOrder',
  'refine.fixedCli',
  'turns.assistantDetail',
  'memory.maxArchiveSnapshots',
  'launchArgs.claude',
  'launchArgs.codex',
  'launchArgs.agy',
] as const;

/** 사용자 전역에 값이 있는 옛 설정만 모은다. 기본값과 워크스페이스 단위 값은 옮기지 않는다. */
export function readLegacySettings(): SettingsPatch {
  const cfg = vscode.workspace.getConfiguration(OLD_SECTION);
  const out: Record<string, unknown> = {};
  for (const key of LEGACY_KEYS) {
    const v = cfg.inspect<unknown>(key)?.globalValue;
    if (v !== undefined) out[key] = v;
  }
  return out as SettingsPatch;
}

/**
 * core 동작 설정 파일을 편집기로 연다. 파일이 아직 없으면(깨끗한 설치) 그 경로의 untitled 문서로 열어
 * 저장하면 그 자리에 생기게 한다. 파일을 미리 만들지 않는다 — 만들면 옛 설정 이전(settings.migrate는
 * 파일이 없을 때만 받는다)을 막는다.
 */
export async function openSettingsFile(file: string, exists: (p: string) => boolean = existsSync): Promise<void> {
  // 저장 루트는 core 설치만 만든다. 없을 때 여기서 저장하면 폴더가 생겨 core가 AgentBridge 데이터를 옮기지 않는다(spec/03 12.3절).
  if (!exists(dirname(file))) {
    void vscode.window.showWarningMessage(vscode.l10n.t('Ergane: Settings open after Ergane core starts.'));
    return;
  }
  const uri = vscode.Uri.file(file);
  await vscode.commands.executeCommand('vscode.open', exists(file) ? uri : uri.with({ scheme: 'untitled' }));
}

/** 붙을 때마다 옛 설정 값을 settings.migrate로 보낸다. 파일이 이미 있으면 core가 무시한다. 보냈으면 true. */
export async function migrateLegacySettings(api: CoreApi): Promise<boolean> {
  const values = readLegacySettings();
  if (Object.keys(values).length === 0) return false;
  await api.settings.migrate({ values });
  return true;
}

const VIEW_KEYS = ['board.cardSize', 'session.confirmClose'] as const;
const VIEW_MOVED = 'agentbridge.viewSettingsMoved';

/** 옛 이름의 화면 설정(사용자 전역 값)을 새 키로 한 번만 옮긴다. 새 키에 값이 있으면 두고, 옛 값은 지우지 않는다. */
export async function moveViewSettings(state: vscode.Memento): Promise<void> {
  if (state.get(VIEW_MOVED)) return;
  const old = vscode.workspace.getConfiguration(OLD_SECTION);
  const now = vscode.workspace.getConfiguration('ergane');
  for (const key of VIEW_KEYS) {
    const value = old.inspect(key)?.globalValue;
    if (value !== undefined && now.inspect(key)?.globalValue === undefined) {
      await now.update(key, value, vscode.ConfigurationTarget.Global);
    }
  }
  await state.update(VIEW_MOVED, true);
}
