// 메모리 명령 감싸기(packages/ui 프로토콜). 목록·문서·고정·삭제는 모두 워크스페이스 id를 싣는다.
// 프로젝트 기억의 자리는 워크스페이스로 정해지고, 전역 기억도 같은 요청 모양을 쓴다(익스텐션 profilePanel과 같음).
import type { MemoryScope } from '@agentbridge/ui/protocol';
import { request } from '../../core/client';

export const listMemory = (workspaceId: string) => request('memory.list', { workspaceId });

export const memoryPaths = (workspaceId: string) => request('memory.paths', { workspaceId });

export const readMemory = (scope: MemoryScope, name: string, workspaceId: string) =>
  request('memory.read', { scope, name, workspaceId });

export const setMemoryPinned = (scope: MemoryScope, name: string, pinned: boolean, workspaceId: string) =>
  request('memory.setPinned', { scope, name, pinned, workspaceId });

export const deleteMemory = (scope: MemoryScope, name: string, workspaceId: string) =>
  request('memory.delete', { scope, name, workspaceId });
