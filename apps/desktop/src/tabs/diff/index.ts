// diff 탭(계획 D6.2, spec/02 6.6절). `openDiffTab(src)`가 여는 탭. 탭은 출처와 경로를 되살린다.
import { basename } from '../../state/actions';
import type { DiffSource } from '../../state/model';
import { defineTabKind } from '../registry';
import { DiffBody } from './Body';

const SOURCES = ['worktree', 'staged', 'commit', 'pr'];

export default defineTabKind<DiffSource>({
  id: 'diff',
  icon: 'file',
  title: (tab) => basename(tab.data.path),
  Body: DiffBody,
  serialize: (data) => data,
  restore: (json) => {
    const d = json as Partial<Record<'source' | 'cwd' | 'path' | 'sha' | 'number', unknown>> | null;
    if (!d || typeof d.cwd !== 'string' || typeof d.path !== 'string' || !SOURCES.includes(d.source as string)) return null;
    if (d.source === 'commit') return typeof d.sha === 'string' ? (d as DiffSource) : null;
    if (d.source === 'pr') return typeof d.number === 'number' ? (d as DiffSource) : null;
    return d.source === 'worktree' || d.source === 'staged' ? (d as DiffSource) : null;
  },
});
