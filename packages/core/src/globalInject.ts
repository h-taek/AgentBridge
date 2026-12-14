// 훅 입력을 읽는 자리. esbuild로 agentbridge-memory.js에 번들된다(옵션 나).
//
// 훅은 프롬프트를 읽지 않는다 (0.11.0 spec/01). 기억은 세션 시작 때 목차로 건네고, 무엇을 열지는
// 모델이 정한다. 여기 남은 것은 세션 id 캡처뿐이다.

function parseStdin(stdinRaw: string): Record<string, unknown> | null {
  if (!stdinRaw || !stdinRaw.trim()) return null;
  let obj: unknown;
  try {
    obj = JSON.parse(stdinRaw);
  } catch {
    return null;
  }
  if (!obj || typeof obj !== 'object' || Array.isArray(obj)) return null;
  return obj as Record<string, unknown>;
}

export function extractSessionIdFromStdin(stdinRaw: string, agent: string): string {
  const rec = parseStdin(stdinRaw);
  if (!rec) return '';
  const keys =
    agent === 'agy' ? ['conversationId', 'conversation_id'] : agent === 'codex' ? ['session_id'] : [];
  for (const k of keys) {
    const v = rec[k];
    if (typeof v === 'string' && v.trim()) return v;
  }
  return '';
}
