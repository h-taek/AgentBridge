// 장기 기억 공유 타입 (0.11.0 spec/02 §1).
//
// 형식은 claude 기본 메모리를 따른다 — 기억 하나가 파일 하나, 머리에 이름·설명·유형.

// 기억이 서는 자리. 전역은 모든 프로젝트에 통하는 것, 프로젝트는 그 저장소에만 해당하는 것.
export const MEMORY_SCOPES = ['global', 'project'] as const;
export type MemoryScope = (typeof MEMORY_SCOPES)[number];

// claude 기본 메모리의 네 유형.
export const MEMORY_TYPES = ['user', 'feedback', 'project', 'reference'] as const;
export type MemoryType = (typeof MEMORY_TYPES)[number];

// 목차 예산(목차 파일 하나 9,000바이트)을 맞추기 위한 칸 상한.
export const MEMORY_CAPS = {
  name: 60,
  description: 150,
  body: 20_000,
} as const;

// 쓰기 입력 하나.
export type MemoryInput = {
  name: string;
  description: string;
  type: MemoryType;
  body: string;
};
