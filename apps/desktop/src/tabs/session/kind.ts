// 세션·터미널 탭 종류의 공통 정의: 제목, 되살리기, 닫기 확인(spec/02 2.2절), 창 닫기 확인에 모을 줄.
import type { Component } from 'solid-js';
import type { SessionListItem } from '@agentbridge/ui/protocol';
import { request } from '../../core/client';
import { LOCAL } from '../../core/ref';
import { deviceOfSession } from '../../core/sessionDevice';
import { t } from '../../i18n';
import { confirm } from '../../overlays';
import { findTab, sessionIdOf, sessionTitle } from '../../state/actions';
import type { SessionTabData, Tab } from '../../state/model';
import { state } from '../../state/store';
import { defineTabKind, type TabKind } from '../registry';
import { SessionBody, type SessionKindId } from './Body';
import { closeNeedsPlan, decideClose, type SessionController } from './controller';
import { live } from './live';

type SessionTab = Tab & { data: SessionTabData };

function listItem(tab: SessionTab): SessionListItem | undefined {
  const id = sessionIdOf(tab);
  if (!id) return undefined;
  for (const items of Object.values(state.sessions)) {
    const item = items.find((i) => i.sessionId === id);
    if (item) return item;
  }
  return undefined;
}

/** 탭 제목: 세션 목록의 이름(spec/02 2.5절), 아직 없으면 탭을 열 때의 이름. */
function title(tab: SessionTab): string {
  const item = listItem(tab);
  return item ? sessionTitle(item) : tab.title;
}

/** 되살린다. pending은 만든 세션이 없으므로 버린다. */
function restore(json: unknown): SessionTabData | null {
  const sessionId = (json as { sessionId?: unknown } | null)?.sessionId;
  return typeof sessionId === 'string' && sessionId ? { sessionId } : null;
}

/** 이 탭을 닫으면 작업 중인 세션이 끝나는가(core의 closePlan으로 판정, 판정할 수 없으면 아니다). */
async function endsWork(ctl: SessionController): Promise<boolean> {
  // 원격 세션은 화면이 떠나도 끝나지 않는다. 탭을 닫을 때 끝낼지는 remoteClose.ts가 따로 묻는다(spec/02 6.12절).
  if (ctl.sessionId && deviceOfSession(ctl.sessionId) !== LOCAL) return false;
  const state = { shuttingDown: false, removed: ctl.removed, running: ctl.running };
  if (!closeNeedsPlan(state) || !ctl.attached || !ctl.sessionId) return false;
  const plan = await request('session.closePlan', { sessionId: ctl.sessionId }).catch(() => null);
  return decideClose(state, plan) === 'ask';
}

async function beforeClose(tab: SessionTab): Promise<boolean> {
  const entry = live.get(tab.id);
  if (!entry || !(await endsWork(entry.ctl))) return true;
  const choice = await confirm({
    title: t('session.close.title', [title(tab)]),
    body: t('session.close.body'),
    actions: [
      { id: 'cancel', label: t('shell.common.cancel') },
      { id: 'close', label: t('shell.common.close'), primary: true },
    ],
  });
  return choice === 'close';
}

async function quitItem(tab: SessionTab) {
  const entry = live.get(tab.id);
  if (!entry || !(await endsWork(entry.ctl))) return null;
  const path = findTab(state, tab.id)?.path;
  const workspace = state.workspaces.find((w) => w.path === path)?.title ?? path ?? '';
  return { label: title(tab), workspace, harness: listItem(tab)?.model ?? entry.ctl.harness ?? undefined };
}

export function defineSessionKind(id: SessionKindId): TabKind<SessionTabData> {
  const Body: Component<{ tab: SessionTab; visible: boolean; focused: boolean }> = (props) =>
    SessionBody({
      get tab() {
        return props.tab;
      },
      get visible() {
        return props.visible;
      },
      get focused() {
        return props.focused;
      },
      kind: id,
    });
  return defineTabKind<SessionTabData>({
    id,
    icon: 'term',
    title,
    Body,
    serialize: (data) => ('sessionId' in data ? { sessionId: data.sessionId } : data),
    restore,
    beforeClose,
    quitItem,
  });
}
