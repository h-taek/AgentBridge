// 연결 상태별 화면(spec/03 2.2·2.3절). 문구는 익스텐션 것(머리 'Ergane: '를 뗐다).
// - confirm-replace: 확인 창(취소 · 새 core로 전환). 취소는 answerReplace(false)라 waiting-replace로 기다린다.
// - update-needed · old-windows: 알림. old-windows는 옛 창이 없어지면 닫는다.
// - failed: 알림 + '다시 시도'(요청 하나를 보내면 백엔드가 다시 붙기를 시작한다).
// - connecting · waiting-replace · old-windows: 왼쪽 세션 목록 자리에 불러오는 중 표시(LeftPanel).
// - 읽기 전용: core가 보내는 recovery-failed 알림으로 보인다(따로 표시하지 않는다).
import { createEffect, createRoot, on as track } from 'solid-js';
import { answerReplace, conn, request } from '../core/client';
import { t } from '../i18n';
import { confirm, toast } from '../overlays';

export function startConnectionScreens(): () => void {
  return createRoot((dispose) => {
    const asked = new Set<string>();
    const told = new Set<string>();
    // 실패 알림은 실패로 들어설 때와 '다시 시도' 뒤 다시 실패를 알려 올 때 띄운다.
    let last: string | null = null;
    let retried = false;
    let oldWindowsGone: (() => void) | null = null;
    createEffect(
      track(conn, (c) => {
        if (c.state !== 'old-windows') oldWindowsGone?.();
        if (c.state === 'confirm-replace' && c.questionId && !asked.has(c.questionId)) {
          const questionId = c.questionId;
          asked.add(questionId);
          void confirm({
            title: t('shell.conn.replaceTitle', [c.runningSessions ?? 0]),
            actions: [
              { id: 'cancel', label: t('shell.common.cancel') },
              { id: 'replace', label: t('shell.conn.replace'), primary: true },
            ],
          }).then((choice) => answerReplace(questionId, choice === 'replace'));
        } else if (c.state === 'update-needed' && !told.has(`update:${c.epoch}`)) {
          told.add(`update:${c.epoch}`);
          void toast({ kind: 'warn', message: t('shell.conn.updateNeeded') });
        } else if (c.state === 'old-windows' && !told.has('old-windows')) {
          told.add('old-windows');
          const until = new Promise<void>((resolve) => (oldWindowsGone = resolve));
          void toast({ kind: 'warn', message: t('shell.conn.oldWindows'), until });
        } else if (c.state === 'failed' && (last !== 'failed' || retried)) {
          retried = false;
          void toast({
            kind: 'error',
            message: t('shell.conn.failed', [c.error ?? '']),
            actions: [{ id: 'retry', label: t('shell.conn.retry') }],
          }).then((choice) => {
            if (choice !== 'retry') return;
            retried = true;
            void request('core.ping', {}).catch(() => undefined);
          });
        }
        last = c.state;
      }),
    );
    return dispose;
  });
}
