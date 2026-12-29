import * as vscode from 'vscode';
import type { NoticeEvent, NoticeKind } from '@ergane/ui/protocol';
import { actionLabel, noticeMessage, type MessageLanguage } from '@ergane/ui/messages';
import { displayLanguage } from './language';
import type { CoreApi } from './coreApi';
import * as output from '../log/output';

// core의 notice 이벤트를 VS Code 알림으로 보인다(spec/03 5.5절). 문장과 단추 이름은 공용 사전으로 만들고(5.1절),
// 화면은 같은 알림을 연결마다 한 번만 보이고(번호는 core마다 새로 센다), core가 준 '다시 표시 안 함' 단추를 누르면
// 그 종류를 전역 상태에 기억한다.

type Level = 'info' | 'warn' | 'error';

/** core가 보내는 '다시 표시 안 함' 단추의 id(crates/core protocol notice_action_id::MUTE). */
const MUTE_ACTION = 'mute';

// core가 화면보다 먼저 새 종류를 내도 문구는 그대로 보이게, 모르는 종류는 info로 본다(planNotice).
const LEVEL: Partial<Record<NoticeKind, Level>> = {
  'refine-fallback': 'warn',
  'refine-failed': 'info',
  'refine-no-candidate': 'warn',
  'launch-args-dropped': 'warn',
  'cli-not-found': 'warn',
  'rename-failed': 'warn',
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
export function planNotice(n: NoticeEvent, seen: ReadonlySet<string>, muted: (k: NoticeKind) => boolean, language: MessageLanguage): NoticePlan | undefined {
  if (seen.has(n.noticeId) || muted(n.kind)) return undefined;
  return {
    level: LEVEL[n.kind] ?? 'info',
    message: `Ergane: ${noticeMessage(language, n)}`,
    actions: (n.actions ?? []).map((a) => ({ ...a, label: actionLabel(language, a) })),
  };
}

const FIRST_RUN_KEY = 'notify.firstRunDone';
const mutedKey = (kind: string): string => `notify.muted.${kind}`;

let storage: vscode.Memento | undefined;
const seen = new Set<string>();
/** 연결의 끝(onDisconnected)을 구독한 CoreApi. */
const watched = new WeakSet<CoreApi>();

export function init(state: vscode.Memento): void {
  storage = state;
}

/** 알림을 낸 연결이 끝났다 — 본 번호를 비운다(새 core는 notice-1부터 센다). 옛 알림의 단추는 연결에 묶여 있어 새 연결로 가지 않는다. */
function connectionLost(): void {
  seen.clear();
}

const isMuted = (kind: NoticeKind): boolean => storage?.get<boolean>(mutedKey(kind), false) ?? false;

/** core가 보낸 알림 하나를 보인다. 단추를 누르면 core에 알리고, 설정 파일 안내는 편집기로 연다. */
export async function showNotice(n: NoticeEvent, api: CoreApi, openSettings: () => Thenable<unknown>): Promise<void> {
  // 이벤트 처리기가 동기로 부르는 첫 줄에서 알림을 낸 연결을 잡는다. 단추는 그 연결로만 보낸다(await 뒤에는 연결이 바뀌었을 수 있다).
  const issuedOn = api.currentConnection();
  // 연결 수명으로만 본 번호를 비운다. 같은 core도 상시 알림을 키 순으로 다시 보내 번호가 거꾸로 올 수 있다.
  if (!watched.has(api)) {
    watched.add(api);
    api.onDisconnected(connectionLost);
  }
  const plan = planNotice(n, seen, isMuted, displayLanguage());
  if (!plan) return;
  seen.add(n.noticeId);
  const buttons = plan.actions.map((a) => a.label);
  const show =
    plan.level === 'error' ? vscode.window.showErrorMessage
    : plan.level === 'warn' ? vscode.window.showWarningMessage
    : vscode.window.showInformationMessage;
  const choice = await show(plan.message, ...buttons);
  if (!choice) return;
  const action = plan.actions.find((a) => a.label === choice);
  if (!action) return;
  // '다시 표시 안 함'는 core 단추 하나로 처리한다 — core에 알리는 것과 함께 이 화면의 전역 상태에도 남긴다.
  if (action.id === MUTE_ACTION) await storage?.update(mutedKey(n.kind), true);
  // 알림을 낸 연결이 이미 끝났으면(저장을 기다리는 사이, 또는 준비를 기다리는 사이 포함) 요청이 끊김으로 실패한다 — 새 core로 가지 않는다.
  try {
    if (issuedOn === null) throw new Error('알림을 낸 연결이 없다');
    await api.notice.action({ noticeId: n.noticeId, actionId: action.id }, issuedOn);
  } catch (err) {
    output.warn(`notice: action failed — ${err instanceof Error ? err.message : String(err)}`);
  }
  if (n.kind === 'settings-invalid') await openSettings();
}

/** 처음 설치한 뒤 첫 활성화에는 사이드바를 연다. */
export function openSidebarOnFirstRun(): void {
  if (!storage || storage.get<boolean>(FIRST_RUN_KEY, false)) return;
  void storage.update(FIRST_RUN_KEY, true);
  void vscode.commands.executeCommand('ergane.sessions.focus');
}
