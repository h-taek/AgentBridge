// 훅 입력을 읽는 자리. esbuild로 agentbridge-memory.js에 번들된다(옵션 나).
//
// 훅은 프롬프트를 읽지 않는다 (0.11.0 spec/01). 기억은 세션 시작 때 목차로 건네고, 무엇을 열지는
// 모델이 정한다. 여기 남은 것은 세션 id 캡처와 agy 호출 순번뿐이다.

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

// agy PreInvocation의 모델 호출 순번. 한 턴에 여러 번 뜨는 훅에서 첫 번째만 고르는 데 쓴다
// (research 03 §2-4 — 턴마다 0으로 돌아간다). 값을 못 읽으면 null이고, 그때는 게이트를
// 걸지 않는다 — 판정할 수 없다고 주입을 막으면 맥락이 통째로 사라진다.
export function extractInvocationNum(stdinRaw: string): number | null {
  const v = parseStdin(stdinRaw)?.invocationNum;
  return typeof v === 'number' && Number.isFinite(v) ? v : null;
}
