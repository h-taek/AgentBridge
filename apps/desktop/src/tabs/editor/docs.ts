// 열린 편집기 · 노트북 탭의 파일 상태(탭 id → FileDoc). 탭 제목의 '(삭제됨)'과 닫기 확인(discardItem)이 읽는다.
import { createStore } from 'solid-js/store';
import type { FileDoc } from './doc';

export const [docs, setDocs] = createStore<Record<string, FileDoc | undefined>>({});
