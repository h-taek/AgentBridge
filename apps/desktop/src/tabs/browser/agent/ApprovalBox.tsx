import { Show } from 'solid-js';
import { t } from '../../../i18n';
import { state } from '../../../state/store';
import { harnessColor } from '../../../ui/dot';
import { answerApproval, approvalFor } from './approval';
import { sessionLabel } from './session';
import './agent.css';

export function ApprovalBox(props: { tabId: string }) {
  const approval = () => approvalFor(props.tabId);
  const session = () => Object.values(state.sessions).flat().find((item) => item.sessionId === approval()?.sessionId);
  return <Show when={approval()}>{(item) => <div class="ovf dlg agent-approval" data-probe="browser.approval">
    <h4>{t('browser.approval.title')}</h4>
    <p class="agent-approval-session"><span class="agent-approval-harness" style={{ background: session()?.model ? harnessColor(session()!.model!) : 'transparent' }} />{sessionLabel(item().sessionId)}</p>
    <p>{item().origin}</p>
    <div class="bt">
      <button class="btn2" onClick={() => answerApproval(props.tabId, 'deny')}>{t('browser.approval.deny')}</button>
      <button class="btn2" onClick={() => answerApproval(props.tabId, 'always')}>{t('browser.approval.always')}</button>
      <button class="btn2 pri" onClick={() => answerApproval(props.tabId, 'once')}>{t('browser.approval.once')}</button>
    </div>
  </div>}</Show>;
}
