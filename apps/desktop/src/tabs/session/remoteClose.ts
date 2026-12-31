// 이 앱에서 원격 세션 · 터미널의 탭을 닫을 때 원격 기기에서도 끝낼지 정한다(spec/02 6.12절). 화면이 떠나는 것만으로는 끝나지 않아 따로 알린다.
import { connOf, request } from '../../core/client';
import { LOCAL } from '../../core/ref';
import { deviceOfSession } from '../../core/sessionDevice';
import { t } from '../../i18n';
import { confirm, toast } from '../../overlays';
import { sessionIdOf, sessionTitle } from '../../state/actions';
import type { Tab } from '../../state/model';
import { errorText, state } from '../../state/store';

/** 닫을 탭 가운데 원격 기기에서 끝낼 세션 id. 터미널은 묻지 않고 넣고, 에이전트 세션은 `ask`일 때 물어서 넣는다. 취소하면 null. */
export async function askRemoteEnd(tabs: readonly Tab[], ask: boolean): Promise<string[] | null> {
  const items = Object.values(state.sessions).flat();
  const running = tabs.flatMap((tab) => {
    const id = tab.kind === 'session' || tab.kind === 'terminal' ? sessionIdOf(tab) : undefined;
    const device = id ? deviceOfSession(id) : LOCAL;
    if (!id || device === LOCAL || connOf(device).state !== 'ready') return [];
    const item = items.find((i) => i.sessionId === id);
    // 목록에 아직 없으면(방금 띄움) 도는 것으로 본다.
    return item && !item.running ? [] : [{ id, device, terminal: tab.kind === 'terminal', title: item ? sessionTitle(item) : tab.title }];
  });
  const terminals = running.filter((x) => x.terminal).map((x) => x.id);
  const agents = running.filter((x) => !x.terminal);
  if (!ask || agents.length === 0) return terminals;
  const many = agents.length > 1;
  const choice = await confirm({
    probe: 'overlay.remote-close',
    title: many ? t('session.remoteClose.titleMany', [agents.length]) : t('session.remoteClose.title', [agents[0].title]),
    body: t('session.remoteClose.body', [[...new Set(agents.map((x) => x.device))].join(', ')]),
    list: many ? agents.map((x) => ({ label: x.title, detail: x.device })) : undefined,
    actions: [
      { id: 'cancel', label: t('shell.common.cancel') },
      { id: 'end', label: t('session.remoteClose.end') },
      { id: 'keep', label: t('session.remoteClose.keep'), primary: true },
    ],
  });
  if (choice === 'end') return [...terminals, ...agents.map((x) => x.id)];
  return choice === 'keep' ? terminals : null;
}

export function endRemote(sessionIds: readonly string[]): void {
  for (const sessionId of sessionIds)
    request('session.end', { sessionId }).catch((e) => void toast({ kind: 'error', message: t('session.remoteClose.failed', [errorText(e)]) }));
}
