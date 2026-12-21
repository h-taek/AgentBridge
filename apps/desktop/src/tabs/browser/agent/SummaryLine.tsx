import { Show } from 'solid-js';
import { t } from '../../../i18n';
import { state } from '../../../state/store';
import { harnessColor } from '../../../ui/dot';
import { answerApproval, approvalFor } from './approval';
import { cut, ownerOf } from './owners';
import { setSummary } from './summary';
import { summaryOf } from './summary';
import { sessionLabel } from './session';

/** 조작 끊기: 그 탭을 세션에서 떼고, 띠 글과 승인 대기를 걷는다. */
function stop(tabId: string): void {
  const sessionId = ownerOf(tabId)?.sessionId ?? '';
  cut(tabId);
  setSummary(tabId, sessionId, undefined);
  if (approvalFor(tabId)) answerApproval(tabId, 'deny');
}

export function Summary(props: { tabId: string }) {
  const owner = () => ownerOf(props.tabId);
  const summary = () => summaryOf(props.tabId);
  const session = () => Object.values(state.sessions).flat().find((s) => s.sessionId === owner()?.sessionId);
  return <Show when={owner()}><div class="agent-summary-band" data-probe="browser.agent.summary">
    <span class="agent-summary-dot" style={{ background: session()?.model ? harnessColor(session()!.model!) : 'transparent' }} />
    <Show when={summary()} fallback={<span class="agent-summary-text idle">{t('browser.summary.idle', { session: sessionLabel(owner()!.sessionId) })}</span>}>
      {(item) => <span class="agent-summary-text">{item().text}</span>}
    </Show>
    <button type="button" class="agent-summary-cut" data-probe="browser.agent.cut" onClick={() => stop(props.tabId)}>{t('browser.summary.cut')}</button>
  </div></Show>;
}
