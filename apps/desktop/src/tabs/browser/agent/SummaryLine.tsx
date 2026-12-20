import { Show } from 'solid-js';
import { t } from '../../../i18n';
import { state } from '../../../state/store';
import { harnessColor } from '../../../ui/dot';
import { ownerOf } from './owners';
import { summaryOf } from './summary';
import { sessionLabel } from './session';

export function Summary(props: { tabId: string }) {
  const owner = () => ownerOf(props.tabId);
  const summary = () => summaryOf(props.tabId);
  const session = () => Object.values(state.sessions).flat().find((s) => s.sessionId === owner()?.sessionId);
  return <Show when={owner()}><div class="agent-summary-band" data-probe="browser.agent.summary">
    <span class="agent-summary-dot" style={{ background: session()?.model ? harnessColor(session()!.model!) : 'transparent' }} />
    <Show when={summary()} fallback={<span class="agent-summary-text idle">{t('browser.summary.idle', { session: sessionLabel(owner()!.sessionId) })}</span>}>
      {(item) => <span class="agent-summary-text">{item().text}</span>}
    </Show>
  </div></Show>;
}
