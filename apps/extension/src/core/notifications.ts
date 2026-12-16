import * as vscode from 'vscode';
import type { NoticeEvent, NoticeKind } from '@agentbridge/ui/protocol';
import type { CoreApi } from './coreApi';
import * as output from '../log/output';

// core의 notice 이벤트를 VS Code 알림으로 보인다(spec/03 5.5절). 문구와 단추는 core가 정하고,
// 화면은 같은 알림을 연결마다 한 번만 보이고(번호는 core마다 새로 센다), core가 준 '다시 보지 않기' 단추를 누르면
// 그 종류를 전역 상태에 기억한다.
// CLI 없음 안내만 core가 모르는 일(세션을 띄우는 쪽의 사정)이라 화면이 직접 낸다.

type Level = 'info' | 'warn' | 'error';

/** core가 보내는 '다시 보지 않기' 단추의 id(crates/core protocol notice_action_id::MUTE). */
const MUTE_ACTION = 'mute';

const LEVEL: Record<NoticeKind, Level> = {
  'refine-fallback': 'warn',
  'refine-failed': 'info',
  'refine-no-candidate': 'warn',
  'launch-args-dropped': 'warn',
  'codex-hooks-trust': 'info',
  'hook-failed': 'warn',
  'orphan-trees-cleaned': 'info',
  'settings-invalid': 'warn',
  'recovery-failed': 'error',
};

export interface NoticePlan {
  level: Level;
  message: string;
  /** core가 준 단추. 누르면 notice.action. */
  actions: Array<{ id: string; label: string }>;
}

/** 알림을 어떻게 보일지 정한다. 이미 본 알림이거나 끈 종류면 undefined. */
export function planNotice(n: NoticeEvent, seen: ReadonlySet<string>, muted: (k: NoticeKind) => boolean): NoticePlan | undefined {
  if (seen.has(n.noticeId) || muted(n.kind)) return undefined;
  return {
    level: LEVEL[n.kind] ?? 'info',
    message: `AgentBridge: ${n.message}`,
    actions: n.actions ?? [],
  };
}

const FIRST_RUN_KEY = 'notify.firstRunDone';
const mutedKey = (kind: string): string => `notify.muted.${kind}`;

let storage: vscode.Memento | undefined;
const seen = new Set<string>();
/** core 연결 세대. 알림을 낸 연결이 끝나면 올라가, 옛 알림의 늦은 단추가 새 연결로 가지 않게 한다. */
let generation = 0;
/** 연결의 끝(onDisconnected)을 구독한 CoreApi. */
const watched = new WeakSet<CoreApi>();
let cliNotFoundShown = false;

export function init(state: vscode.Memento): void {
  storage = state;
}

/** 알림을 낸 연결이 끝났다 — 본 번호를 비우고(새 core는 notice-1부터 센다), 옛 연결이 낸 알림의 늦은 단추를 무효로 만든다. */
function connectionLost(): void {
  seen.clear();
  generation += 1;
}

const isMuted = (kind: NoticeKind): boolean => storage?.get<boolean>(mutedKey(kind), false) ?? false;

/** core가 보낸 알림 하나를 보인다. 단추를 누르면 core에 알리고, 설정 파일 안내는 편집기로 연다. */
export async function showNotice(n: NoticeEvent, api: CoreApi, openSettings: () => Thenable<unknown>): Promise<void> {
  // 연결 수명으로만 세대를 가른다. 같은 core도 상시 알림을 키 순으로 다시 보내 번호가 거꾸로 올 수 있다.
  if (!watched.has(api)) {
    watched.add(api);
    api.onDisconnected(connectionLost);
  }
  const plan = planNotice(n, seen, isMuted);
  if (!plan) return;
  seen.add(n.noticeId);
  const issuedBy = generation;
  const buttons = plan.actions.map((a) => a.label);
  const show =
    plan.level === 'error' ? vscode.window.showErrorMessage
    : plan.level === 'warn' ? vscode.window.showWarningMessage
    : vscode.window.showInformationMessage;
  const choice = await show(plan.message, ...buttons);
  if (!choice) return;
  const action = plan.actions.find((a) => a.label === choice);
  if (!action) return;
  // '다시 보지 않기'는 core 단추 하나로 처리한다 — core에 알리는 것과 함께 이 화면의 전역 상태에도 남긴다.
  if (action.id === MUTE_ACTION) await storage?.update(mutedKey(n.kind), true);
  // 보내는 순간 알림을 낸 연결이 이미 끝났으면(저장을 기다리는 사이 포함) 그 단추는 새 연결로 보내지 않는다.
  if (issuedBy !== generation) {
    output.log(`notice: ${n.noticeId}의 단추는 끊긴 연결의 알림이라 보내지 않는다`);
    return;
  }
  try {
    await api.notice.action({ noticeId: n.noticeId, actionId: action.id });
  } catch (err) {
    output.warn(`notice: action failed — ${err instanceof Error ? err.message : String(err)}`);
  }
  if (n.kind === 'settings-invalid') await openSettings();
}

/** 처음 설치한 뒤 첫 활성화에는 사이드바를 연다. */
export function openSidebarOnFirstRun(): void {
  if (!storage || storage.get<boolean>(FIRST_RUN_KEY, false)) return;
  void storage.update(FIRST_RUN_KEY, true);
  void vscode.commands.executeCommand('agentbridge.sessions.focus');
}

export function notifyCliNotFound(name: string): void {
  if (cliNotFoundShown) return;
  cliNotFoundShown = true;
  void vscode.window.showWarningMessage(
    vscode.l10n.t('AgentBridge: `{0}` CLI not found in PATH. Install it first.', name),
  );
}
