import * as vscode from 'vscode';
import type { SettingsPatch } from '@agentbridge/ui/protocol';
import type { CoreApi } from '../core/coreApi';

// 익스텐션에 남은 VS Code 설정은 화면 동작 둘뿐이다(spec/03 13.2절). core 동작 설정은 core의
// ~/agentbridge/settings.json이 정본이다. 여기는 옛 VS Code 설정 값을 그쪽으로 한 번 옮기는 길만 둔다.

const SECTION = 'agentbridge';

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
  const cfg = vscode.workspace.getConfiguration(SECTION);
  const out: Record<string, unknown> = {};
  for (const key of LEGACY_KEYS) {
    const v = cfg.inspect<unknown>(key)?.globalValue;
    if (v !== undefined) out[key] = v;
  }
  return out as SettingsPatch;
}

/** 붙을 때마다 옛 설정 값을 settings.migrate로 보낸다. 파일이 이미 있으면 core가 무시한다. 보냈으면 true. */
export async function migrateLegacySettings(api: CoreApi): Promise<boolean> {
  const values = readLegacySettings();
  if (Object.keys(values).length === 0) return false;
  await api.settings.migrate({ values });
  return true;
}

// ── 옛 모듈용(B6에서 옛 core 모듈과 함께 삭제) ─────────────────────────────
// 옛 coreInstances·turnRecorder·turnsStore가 아직 읽는다. 새 구조는 이 값을 쓰지 않는다 — 설정은 core가 쥔다.
import type { CliKind } from '../shared/types';

type RefinePolicy = 'priority' | 'fixed' | 'active' | 'off';
type AssistantDetail = 'full' | 'compact' | 'minimal';

export interface AgentBridgeConfig {
  refinePolicy: RefinePolicy;
  refinePriorityOrder: CliKind[];
  refineFixedCli: CliKind;
  assistantDetail: AssistantDetail;
  maxArchiveSnapshots: number;
}


function read(): AgentBridgeConfig {
  const cfg = vscode.workspace.getConfiguration(SECTION);
  return {
    refinePolicy: cfg.get<RefinePolicy>('refine.policy', 'active'),
    refinePriorityOrder: cfg.get<CliKind[]>('refine.priorityOrder', ['agy', 'codex', 'claude']),
    refineFixedCli: cfg.get<CliKind>('refine.fixedCli', 'agy'),
    assistantDetail: cfg.get<AssistantDetail>('turns.assistantDetail', 'compact'),
    maxArchiveSnapshots: Math.max(5, cfg.get<number>('memory.maxArchiveSnapshots', 15)),
  };
}

let cached: AgentBridgeConfig = read();

export function getConfig(): AgentBridgeConfig {
  return cached;
}

// 띄우는 순간마다 읽으므로 캐시하지 않는다 (0.10.0 spec/01 §2).
export function readLaunchArgs(kind: CliKind): string[] {
  const raw = vscode.workspace.getConfiguration(SECTION).get<unknown>(`launchArgs.${kind}`);
  if (!Array.isArray(raw)) return [];
  return raw.filter((item): item is string => typeof item === 'string');
}

export function registerConfigWatcher(context: vscode.ExtensionContext): void {
  context.subscriptions.push(
    vscode.workspace.onDidChangeConfiguration((e) => {
      if (e.affectsConfiguration(SECTION)) {
        cached = read();
      }
    }),
  );
}
