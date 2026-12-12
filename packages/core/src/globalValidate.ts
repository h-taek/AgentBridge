// 기억 쓰기 입력 검사 (0.11.0 spec/02 §1.2).
import { MEMORY_CAPS, MEMORY_TYPES, type MemoryInput, type MemoryType } from './shared/global';

export class MemoryInputError extends Error {}

// 이름은 식별자이자 파일 이름이다. 소문자·한글 등 글자와 숫자를 하이픈으로 잇는다.
const NAME_RE = /^[\p{Ll}\p{Lo}\p{N}]+(?:-[\p{Ll}\p{Lo}\p{N}]+)*$/u;

export function validateMemoryName(name: string): string {
  const v = String(name ?? '').trim();
  if (!v) throw new MemoryInputError('--name이 비어 있다');
  if (v.length > MEMORY_CAPS.name) throw new MemoryInputError(`--name은 ${MEMORY_CAPS.name}자 이하다`);
  if (!NAME_RE.test(v)) {
    throw new MemoryInputError('--name은 소문자·한글·숫자를 하이픈으로 이은 것이다 (예: release-flow)');
  }
  return v;
}

export function validateMemoryType(type: string | undefined): MemoryType {
  if (!type || !(MEMORY_TYPES as readonly string[]).includes(type)) {
    throw new MemoryInputError(`--type은 다음 중 하나다: ${MEMORY_TYPES.join(', ')}`);
  }
  return type as MemoryType;
}

export function validateMemoryDescription(description: string): string {
  const v = String(description ?? '').trim();
  if (!v) throw new MemoryInputError('--description이 비어 있다');
  if (/[\r\n]/.test(v)) throw new MemoryInputError('--description은 한 줄이다');
  if (v.length > MEMORY_CAPS.description) {
    throw new MemoryInputError(`--description은 ${MEMORY_CAPS.description}자 이하다`);
  }
  return v;
}

export function validateMemoryBody(body: string): string {
  const v = String(body ?? '').trim();
  if (!v) throw new MemoryInputError('--body가 비어 있다');
  if (v.length > MEMORY_CAPS.body) throw new MemoryInputError(`--body는 ${MEMORY_CAPS.body}자 이하다`);
  return v;
}

// 새로 쓰는 입력은 네 칸이 다 있어야 한다.
export function validateMemoryInput(input: {
  name?: string;
  description?: string;
  type?: string;
  body?: string;
}): MemoryInput {
  return {
    name: validateMemoryName(input.name ?? ''),
    description: validateMemoryDescription(input.description ?? ''),
    type: validateMemoryType(input.type),
    body: validateMemoryBody(input.body ?? ''),
  };
}
