// 편집기 탭(계획 6절 D4.2, spec/02 6.3절): openFileTab이 여는 탭. 탭은 파일 경로만 되살린다(계획 4.2절).
import { t } from '../../i18n';
import { basename, findTab } from '../../state/actions';
import { state } from '../../state/store';
import { defineTabKind } from '../registry';
import { docs, EditorBody, type EditorTabData } from './Body';

export default defineTabKind<EditorTabData>({
  id: 'editor',
  icon: 'file',
  title: (tab) => {
    const name = basename(tab.data.path);
    return docs[tab.id]?.deleted() ? `${name} ${t('editor.deleted')}` : name;
  },
  Body: EditorBody,
  serialize: (data) => ({ path: data.path }),
  restore: (json) => {
    const path = (json as { path?: unknown } | null)?.path;
    return typeof path === 'string' && path ? { path } : null;
  },
  // 띠가 뜬 탭(바깥 변경과 어긋난 내 수정)을 닫으면 '내 수정 버림'을 묻는다. 그 밖의 수정은 닫을 때 저장한다(Body).
  discardItem: async (tab) => {
    if (!docs[tab.id]?.band()) return null;
    const path = findTab(state, tab.id)?.path;
    const workspace = state.workspaces.find((w) => w.path === path)?.title ?? path ?? '';
    return { label: basename(tab.data.path), workspace };
  },
});
