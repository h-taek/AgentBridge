// 기억 파일과 목차의 글 형식 (0.11.0 spec/02 §1).
//
// 기억 파일은 claude 기본 메모리와 같은 모양이다.
//
//   ---
//   name: <name>
//   description: <한 줄>
//   metadata:
//     type: <유형>
//     pinned: true        ← 고정 항목만
//   ---
//
//   <본문>
//
// 값은 YAML 인용 없이 한 줄 그대로 쓴다. 읽을 때도 `키: ` 뒤를 통째로 값으로 본다 — 설명에
// 콜론이 들어가도 깨지지 않는다.
import { MEMORY_TYPES, type MemoryScope, type MemoryType } from './shared/global';

export type MemoryFileFields = {
  name: string;
  description: string;
  type: MemoryType;
  pinned: boolean;
  body: string;
};

export function renderMemoryFile(f: MemoryFileFields): string {
  const head = [
    '---',
    `name: ${f.name}`,
    `description: ${f.description}`,
    'metadata:',
    `  type: ${f.type}`,
    ...(f.pinned ? ['  pinned: true'] : []),
    '---',
  ];
  const body = f.body.trim();
  return head.join('\n') + '\n\n' + (body ? body + '\n' : '');
}

// 머리가 없거나 이름·유형이 빠진 파일은 null — 기억으로 읽지 않는다.
export function parseMemoryFile(raw: string): MemoryFileFields | null {
  const text = String(raw ?? '').replace(/^﻿/, '');
  const m = text.match(/^---\r?\n([\s\S]*?)\r?\n---(?:\r?\n|$)/);
  if (!m) return null;
  let name = '';
  let description = '';
  let type = '';
  let pinned = false;
  let inMetadata = false;
  for (const line of m[1]!.split(/\r?\n/)) {
    const top = line.match(/^([A-Za-z_]+):\s?(.*)$/);
    if (top) {
      inMetadata = top[1] === 'metadata';
      if (top[1] === 'name') name = top[2]!.trim();
      else if (top[1] === 'description') description = top[2]!.trim();
      continue;
    }
    const nested = line.match(/^\s+([A-Za-z_]+):\s?(.*)$/);
    if (nested && inMetadata) {
      if (nested[1] === 'type') type = nested[2]!.trim();
      else if (nested[1] === 'pinned') pinned = nested[2]!.trim() === 'true';
    }
  }
  if (!name || !(MEMORY_TYPES as readonly string[]).includes(type)) return null;
  const body = text.slice(m[0].length).trim();
  return { name, description, type: type as MemoryType, pinned, body };
}

function oneLine(value: string): string {
  return String(value || '').replace(/\s+/g, ' ').trim();
}

// 목차 (spec/02 §1.4). 고정 항목을 먼저 모으고, 나머지는 유형 순으로 묶는다.
export function renderMemoryIndex(input: {
  scope: MemoryScope;
  docs: Array<{ name: string; description: string; type: MemoryType; pinned: boolean }>;
}): string {
  if (input.docs.length === 0) return '(no entries yet)\n';
  const line = (d: { name: string; description: string }) => {
    const desc = oneLine(d.description);
    return desc ? `- ${d.name} — ${desc}` : `- ${d.name}`;
  };
  const byName = (a: { name: string }, b: { name: string }) => a.name.localeCompare(b.name);
  const out: string[] = [];
  const pinned = input.docs.filter((d) => d.pinned).sort(byName);
  if (pinned.length > 0) out.push('#### Pinned', '', ...pinned.map(line), '');
  for (const type of MEMORY_TYPES) {
    const docs = input.docs.filter((d) => !d.pinned && d.type === type).sort(byName);
    if (docs.length > 0) out.push(`#### ${type}`, '', ...docs.map(line), '');
  }
  return out.join('\n');
}
