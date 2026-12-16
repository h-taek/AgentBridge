import * as vscode from 'vscode';
import type { NoticeEvent, NoticeKind } from '@agentbridge/ui/protocol';
import type { CoreApi } from './coreApi';
import * as output from '../log/output';
import type { CliKind } from '../shared/types';

// core의 notice 이벤트를 VS Code 알림으로 보인다(spec/03 5.5절). 문구와 단추는 core가 정하고,
// 화면은 같은 알림을 한 번만 보이고 '다시 보지 않기'를 종류별로 전역 상태에 기억한다.
// CLI 없음 안내만 core가 모르는 일(세션을 띄우는 쪽의 사정)이라 화면이 직접 낸다.

type Level = 'info' | 'warn' | 'error';

/** 이 종류의 알림에는 '다시 보지 않기'를 붙인다(spec/03 5.5절 표). */
const MUTABLE: ReadonlySet<NoticeKind> = new Set<NoticeKind>(['codex-hooks-trust', 'refine-fallback']);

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
  /** 화면이 붙이는 '다시 보지 않기' 단추가 있는가. */
  mutable: boolean;
}

/** 알림을 어떻게 보일지 정한다. 이미 본 알림이거나 끈 종류면 undefined. */
export function planNotice(n: NoticeEvent, seen: ReadonlySet<string>, muted: (k: NoticeKind) => boolean): NoticePlan | undefined {
  if (seen.has(n.noticeId) || muted(n.kind)) return undefined;
  return {
    level: LEVEL[n.kind] ?? 'info',
    message: `AgentBridge: ${n.message}`,
    actions: n.actions ?? [],
    mutable: MUTABLE.has(n.kind),
  };
}

const FIRST_RUN_KEY = 'notify.firstRunDone';
const mutedKey = (kind: string): string => `notify.muted.${kind}`;

let storage: vscode.Memento | undefined;
const seen = new Set<string>();
let cliNotFoundShown = false;

export function init(state: vscode.Memento): void {
  storage = state;
}

const isMuted = (kind: NoticeKind): boolean => storage?.get<boolean>(mutedKey(kind), false) ?? false;

/** core가 보낸 알림 하나를 보인다. 단추를 누르면 core에 알리고, 설정 파일 안내는 편집기로 연다. */
export async function showNotice(n: NoticeEvent, api: CoreApi, openSettings: () => Thenable<unknown>): Promise<void> {
  const plan = planNotice(n, seen, isMuted);
  if (!plan) return;
  seen.add(n.noticeId);
  const mute = vscode.l10n.t("Don't show again");
  const buttons = [...plan.actions.map((a) => a.label), ...(plan.mutable ? [mute] : [])];
  const show =
    plan.level === 'error' ? vscode.window.showErrorMessage
    : plan.level === 'warn' ? vscode.window.showWarningMessage
    : vscode.window.showInformationMessage;
  const choice = await show(plan.message, ...buttons);
  if (!choice) return;
  if (choice === mute) {
    await storage?.update(mutedKey(n.kind), true);
    return;
  }
  const action = plan.actions.find((a) => a.label === choice);
  if (!action) return;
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

// ── 옛 모듈용(B6에서 옛 core 모듈과 함께 삭제) ─────────────────────────────
// 옛 coreInstances가 아직 부른다. 새 구조에서는 core의 notice 이벤트가 같은 안내를 한다.
const sessionMuted = new Set<string>();

function shouldShow(cat: string): boolean {
  if (sessionMuted.has(cat)) return false;
  if (storage?.get<boolean>(mutedKey(cat), false)) return false;
  sessionMuted.add(cat);
  return true;
}

function mutePerma(cat: string): void {
  void storage?.update(mutedKey(cat), true);
}

export function notifyRefineFailed(reason: string): void {
  if (!shouldShow('refine-failed')) return;
  output.warn(`refine failed: ${reason}`);
  vscode.window.showInformationMessage(
    vscode.l10n.t('AgentBridge: Memory refinement failed — {0}. Will retry on next trigger.', reason),
  );
}

export function notifyRefineOff(): void {
  if (!shouldShow('refine-off')) return;
  output.log('refine is disabled by user setting');
}

export type RefineFallbackReason = 'unavailable' | 'quota' | 'spawn-error';

export function notifyRefineFallback(
  triedCli: string,
  usedModel: string,
  reason: RefineFallbackReason,
): void {
  if (!shouldShow('agy-fallback')) return;
  // "Antigravity CLI not installed"처럼 단정하지 않고 실제 fallback 사유를 그대로 노출.
  // 무료 토큰을 제공하는 agy 외 CLI로 떨어진 경우만 토큰 소모 가능성을 함께 안내.
  const detail = (() => {
    switch (reason) {
      case 'unavailable': return vscode.l10n.t('{0} unavailable (not installed or spawn failed)', triedCli);
      case 'quota': return vscode.l10n.t('{0} quota exhausted', triedCli);
      case 'spawn-error': return vscode.l10n.t('{0} returned an unusable response', triedCli);
    }
  })();
  const tokenNote = usedModel === 'agy' ? '' : vscode.l10n.t(' (may consume your tokens)');
  vscode.window
    .showWarningMessage(
      vscode.l10n.t('AgentBridge: Memory refinement fell back to {0}{1} — {2}.', usedModel, tokenNote, detail),
      vscode.l10n.t('Don\'t show again'),
    )
    .then((choice) => {
      if (choice === vscode.l10n.t('Don\'t show again')) mutePerma('agy-fallback');
    });
}

const notifiedLaunchArgs = new Set<string>();

export function notifyLaunchArgsDropped(kind: CliKind, dropped: string[]): void {
  if (dropped.length === 0) return;
  const joined = dropped.join(' ');
  // 출력 로그는 어댑터가 띄울 때마다 남긴다. 여기서는 창마다 한 번 알림만 띄운다.
  const key = `${kind}:${joined}`;
  if (notifiedLaunchArgs.has(key)) return;
  notifiedLaunchArgs.add(key);
  vscode.window.showWarningMessage(
    vscode.l10n.t(
      'AgentBridge: {0} launch args {1} are set by AgentBridge, so they were left out.',
      kind,
      joined,
    ),
  );
}
