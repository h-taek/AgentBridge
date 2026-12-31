// 커널 출력 반영(spec/02 6.3절 노트북 탭: 출력은 Jupyter 클라이언트와 같은 규칙).
import { describe, expect, it } from 'vitest';
import { applyIopub, fixCarriage, NotebookKernel, type KernelApi, type KernelEvent } from './kernel';
import type { Json } from './model';

describe('kernel outputs', () => {
  // 잡는 결함: 진행 막대(\r로 같은 줄을 덮어씀)가 줄마다 쌓여 출력이 수백 줄로 늘거나, 덮은 글이 짧을 때 앞 글 뒷부분을 지운다.
  it('lets \\r overwrite the line like a terminal and keeps finished lines', () => {
    expect(fixCarriage('10%\r50%\r100%\ndone\n')).toBe('100%\ndone\n');
    expect(fixCarriage('abcdef\rXY')).toBe('XYcdef');
  });

  // 잡는 결함: 같은 스트림을 조각마다 새 출력으로 쌓거나(print가 여러 번이면 덩어리가 갈린다), stdout과 stderr를 섞어 붙이거나,
  // clear_output(wait)을 바로 지워 그림이 깜빡이거나 다음 출력에서 안 지운다.
  it('merges same-name streams, splits stderr, and clears on the next output when asked to wait', () => {
    let s = { outputs: [] as Json[], clearOnNext: false };
    s = applyIopub(s, 'stream', { name: 'stdout', text: 'a\n' });
    s = applyIopub(s, 'stream', { name: 'stdout', text: 'b\n' });
    s = applyIopub(s, 'stream', { name: 'stderr', text: 'warn\n' });
    expect(s.outputs).toEqual([
      { output_type: 'stream', name: 'stdout', text: 'a\nb\n' },
      { output_type: 'stream', name: 'stderr', text: 'warn\n' },
    ]);
    s = applyIopub(s, 'clear_output', { wait: true });
    expect(s.outputs).toHaveLength(2);
    s = applyIopub(s, 'display_data', { data: { 'text/plain': 'x' }, metadata: {} });
    expect(s.outputs).toEqual([{ output_type: 'display_data', data: { 'text/plain': 'x' }, metadata: {} }]);
  });

  // 잡는 결함: 실행 결과를 엉뚱한 셀에 붙이거나(요청 id와 셀을 잇지 못함), 실행이 끝나도 셀이 '실행 중'으로 남거나, 실행 번호를
  // 반영하지 않는다. update_display_data가 그 출력을 바꾸지 못한다.
  it('routes outputs to the cell that sent the request and finishes it on the reply', async () => {
    let emit: (e: KernelEvent) => void = () => undefined;
    const sent: string[] = [];
    const api: KernelApi = {
      specs: async () => [],
      start: async (_s, _c, on) => ((emit = on), 'k1'),
      execute: async (_id, code) => (sent.push(code), `m-${code}`),
      interrupt: async () => undefined,
      restart: async () => undefined,
      shutdown: async () => undefined,
    };
    const outs: Record<string, Json[]> = { a: [{ output_type: 'stream', name: 'stdout', text: 'old' }], b: [] };
    const counts: Record<string, number | null> = {};
    const running = new Set<string>();
    const k = new NotebookKernel(api, '/w', {
      code: (key) => ({ a: 'x=1', b: 'x' })[key],
      outputs: (key) => outs[key],
      setOutputs: (key, o) => (outs[key] = o),
      setCount: (key, n) => (counts[key] = n),
      setRunning: (key, on) => (on ? running.add(key) : running.delete(key)),
      setStatus: () => undefined,
      onError: (m) => {
        throw new Error(m);
      },
    });
    k.choose({ name: 'py', display: 'py', language: 'python', argv: [], specName: 'python3' });
    await k.run(['a', 'b']);
    expect(sent).toEqual(['x=1', 'x']);
    expect(outs.a).toEqual([]);
    emit({ kind: 'iopub', msgType: 'execute_input', parentId: 'm-x', content: { execution_count: 2 } });
    emit({ kind: 'iopub', msgType: 'display_data', parentId: 'm-x', content: { data: { 'text/plain': '1' }, metadata: {}, transient: { display_id: 'd' } } });
    emit({ kind: 'iopub', msgType: 'update_display_data', parentId: 'm-other', content: { data: { 'text/plain': '2' }, metadata: {}, transient: { display_id: 'd' } } });
    emit({ kind: 'reply', msgType: 'execute_reply', parentId: 'm-x=1', content: { status: 'ok' } });
    expect(counts).toEqual({ b: 2 });
    expect(outs.b).toEqual([{ output_type: 'display_data', data: { 'text/plain': '2' }, metadata: {} }]);
    expect([...running]).toEqual(['b']);
  });
});
