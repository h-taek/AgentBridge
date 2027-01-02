// 세션 탭을 여닫는 core 이벤트(spec/03 5.5·7.3절). 탭 종류 모듈을 불러올 때 건다.
//   - session.reveal: 이 화면에서 그 세션을 열고 앞으로(워크스페이스는 workspaceOfSession으로 찾는다).
//   - session.openTab: 탭으로 열되 초점은 옮기지 않고, 보이지 않아도 바로 붙는다(붙지 않은 채 닫히면 core가 이 화면을
//     '붙을 화면'으로 계속 쳐서 세션이 끝나지 않는다, 계획 4.2절).
//   - session.removed: 그 세션 탭을 확인 없이 닫는다.
//   - session.exit: 그 세션 탭을 확인 없이 닫는다(고정된 세션 · 터미널도). 하니스가 스스로 0이 아닌 코드로 끝났으면 알린다(spec/02 2.2절).
//   - session.closeTab: core가 그 세션을 끝내려 한다. 탭을 확인 없이 닫고, 닫으며 평소처럼 core에서 뗀다.
import { renderText } from '@ergane/ui/messages';
import type { SessionExitParams } from '@ergane/ui/protocol';
import { on } from '../../core/client';
import { language } from '../../i18n';
import { toast } from '../../overlays';
import { closeTab, findSessionTab, openSessionTab, state } from '../../state/store';
import { attachNow, liveBySession } from './live';

let started = false;

export function startSessionEvents(): void {
  if (started) return;
  started = true;
  on('session.reveal', (p) => void openSessionTab(p.sessionId, { focus: true }));
  on('session.openTab', (p) => {
    const open = liveBySession(p.sessionId);
    if (open) open.ctl.start();
    else attachNow.add(p.sessionId);
    void openSessionTab(p.sessionId, { focus: false });
  });
  on('session.closeTab', (p) => {
    attachNow.delete(p.sessionId);
    const place = findSessionTab(p.sessionId);
    if (place) closeTab(place.tab.id);
  });
  on('session.removed', (p) => closeEnded(p.sessionId));
  on('session.exit', (p) => {
    warnCrash(p);
    closeEnded(p.sessionId);
  });
}

/** 지워졌거나 끝난 세션의 탭을 닫는다. core에서 떼지 않는다 — 그 사이 다시 열린 세션을 끝내지 않게. */
function closeEnded(sessionId: string): void {
  attachNow.delete(sessionId);
  liveBySession(sessionId)?.ctl.onRemoved();
  const place = findSessionTab(sessionId);
  if (place) closeTab(place.tab.id);
}

function warnCrash(p: SessionExitParams): void {
  if (!p.spontaneous || p.code === 0) return;
  const item = Object.values(state.sessions).flat().find((i) => i.sessionId === p.sessionId);
  const harness = item?.model ?? liveBySession(p.sessionId)?.ctl.harness;
  // 셸의 종료 코드는 마지막 명령의 것이다.
  if (!harness) return;
  const text = (code: string) => renderText(language(), { code, args: { harness, code: String(p.code) } }) ?? '';
  void toast({ kind: 'warn', message: text('session.crashed'), detail: text('session.crashed-detail') });
}
