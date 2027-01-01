import { readRef } from '../../core/ref';
// 편집기 탭(계획 6절 D4.2, spec/02 6.3절): openFileTab이 여는 탭. 탭은 파일 경로만 되살린다(계획 4.2절).
import { t } from '../../i18n';
import { basename, findTab } from '../../state/actions';
import { state } from '../../state/store';
import { defineTabKind } from '../registry';
import { docs, FileTabBody, type EditorTabData } from './Body';

/** 탭 id → 마지막 discardItem이 저장을 마친 수정 세대. */
const settledAt = new Map<string, number>();

export default defineTabKind<EditorTabData>({
  id: 'editor',
  icon: 'file',
  // 저장이 실패한 탭은 VS Code의 고친 표시처럼 점을 남긴다.
  title: (tab) => {
    const doc = docs[tab.id];
    const name = basename(tab.data.path);
    return `${name}${doc?.deleted() ? ` ${t('editor.deleted')}` : ''}${doc?.saveFailed() ? ' ●' : ''}`;
  },
  Body: FileTabBody,
  serialize: (data) => ({ path: data.path }),
  restore: (json) => {
    const path = (json as { path?: unknown } | null)?.path;
    return typeof path === 'string' && path ? { path: readRef(path) } : null;
  },
  // 닫기·끝내기 확인을 모을 때 걸린 저장을 먼저 마친다(그동안 더 친 글까지, 5초 시한). 그래도 남은 수정 — 띠(바깥 변경과
  // 어긋남·저장 충돌)나 저장 오류 — 이거나 시한을 넘기면 '내 수정 버림'을 묻는다.
  discardItem: async (tab) => {
    const doc = docs[tab.id];
    if (!doc) return null;
    const settled = await doc.settle();
    settledAt.set(tab.id, doc.generation);
    if (settled && !doc.band() && !(doc.saveFailed() && doc.dirty())) return null;
    const path = findTab(state, tab.id)?.path;
    const workspace = state.workspaces.find((w) => w.path === path)?.title ?? path ?? '';
    const name = basename(tab.data.path);
    return { label: settled ? name : `${name} ${t('editor.notSaved')}`, workspace };
  },
  changedSinceDiscard: (tab) => {
    const doc = docs[tab.id];
    return !!doc && settledAt.get(tab.id) !== doc.generation;
  },
});
