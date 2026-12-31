// 노트북 탭의 커널 실행(spec/02 6.3절 노트북 탭). 커널 프로세스와 Jupyter 메시지는 백엔드(src-tauri/src/kernel)가 맡고, 여기는
// 실행 요청과 셀을 잇고 커널이 보낸 출력 알림(iopub)을 셀 출력(nbformat)으로 바꾼다. 출력 반영 규칙은 Jupyter 클라이언트와 같다:
// 같은 이름 스트림은 앞 출력에 이어 붙이고(\r은 그 줄을 덮는다), clear_output(wait)은 다음 출력이 올 때 지운다,
// update_display_data는 같은 display_id의 출력을 바꾼다.
import { Channel } from '@tauri-apps/api/core';
import { onHostReady } from '../../../core/devices';
import { deviceOf, LOCAL } from '../../../core/ref';
import { call } from '../../../invoke';
import type { Json } from './model';

export interface KernelSpec {
  name: string;
  display: string;
  language: string;
  argv: string[];
  specName: string;
}

export interface KernelEvent {
  kind: 'iopub' | 'reply' | 'exit';
  msgType?: string;
  parentId?: string | null;
  content?: Json;
  code?: number;
}

export interface KernelApi {
  specs(cwd: string): Promise<KernelSpec[]>;
  start(spec: KernelSpec, cwd: string, onEvent: (e: KernelEvent) => void): Promise<string>;
  execute(id: string, code: string): Promise<string>;
  interrupt(id: string): Promise<void>;
  restart(id: string): Promise<void>;
  shutdown(id: string): Promise<void>;
}

/** 원격 커널마다 다시 붙기를 그만두는 함수. */
const reattach = new Map<string, () => void>();
function forgetKernel(id: string): void {
  reattach.get(id)?.();
  reattach.delete(id);
}

export const tauriKernels: KernelApi = {
  specs: (cwd) => call<KernelSpec[]>('kernel_specs', { cwd }),
  start: async (spec, cwd, onEvent) => {
    let seen = 0;
    const channel = () => {
      const ch = new Channel<KernelEvent & { seq?: number }>();
      ch.onmessage = (e) => {
        seen = e.seq ?? seen;
        onEvent(e);
      };
      return ch;
    };
    const id = await call<string>('kernel_start', { spec, cwd, onEvent: channel() });
    const device = deviceOf(id);
    if (device !== LOCAL) {
      // 끊긴 동안에도 원격에서 돈다. 다시 붙으면 받은 출력 뒤부터 이어 받는다. 그 사이 커널이 사라졌으면(원격 앱이 꺼짐) 끝난 것이다.
      const off = onHostReady((d) => {
        if (d !== device) return;
        call<void>('kernel_attach', { id, after: seen, onEvent: channel() }).catch((e: unknown) => {
          if ((e as { kind?: unknown }).kind !== 'not-found') return;
          forgetKernel(id);
          onEvent({ kind: 'exit' });
        });
      });
      reattach.set(id, off);
    }
    return id;
  },
  execute: (id, code) => call<string>('kernel_execute', { id, code }),
  interrupt: (id) => call<void>('kernel_interrupt', { id }),
  restart: (id) => call<void>('kernel_restart', { id }),
  shutdown: (id) => {
    forgetKernel(id);
    return call<void>('kernel_shutdown', { id });
  },
};

/** 스트림 글의 \r(같은 줄 덮어쓰기, 진행 막대)와 \b(한 글자 지우기)를 푼다. */
export function fixCarriage(text: string): string {
  let t = text;
  while (/[^\n]\x08/.test(t)) t = t.replace(/[^\n]\x08/g, '');
  return t
    .split('\n')
    .map((line) => {
      const parts = line.split('\r');
      if (parts.length === 1) return line;
      // 마지막으로 덮어쓴 글이 앞 글보다 짧으면 앞 글의 뒷부분이 남는다(터미널과 같다). 끝의 \r은 덮을 글이 없다.
      let out = '';
      for (const p of parts) out = p + out.slice(p.length);
      return out;
    })
    .join('\n');
}

/** 셀 하나의 출력 상태(clear_output wait를 기억한다). */
export interface OutputState {
  outputs: Json[];
  clearOnNext: boolean;
}

/** iopub 알림 하나를 셀 출력에 반영한다. 바꿀 것이 없으면 같은 상태를 돌려준다. */
export function applyIopub(state: OutputState, msgType: string, content: Json): OutputState {
  const adds = ['stream', 'display_data', 'execute_result', 'error'];
  let outputs = state.clearOnNext && adds.includes(msgType) ? [] : state.outputs;
  const clearOnNext = state.clearOnNext && !adds.includes(msgType);
  switch (msgType) {
    case 'stream': {
      const last = outputs[outputs.length - 1];
      const text = String(content.text ?? '');
      if (last?.output_type === 'stream' && last.name === content.name) {
        outputs = [...outputs.slice(0, -1), { ...last, text: fixCarriage(String(last.text ?? '') + text) }];
      } else {
        outputs = [...outputs, { output_type: 'stream', name: content.name, text: fixCarriage(text) }];
      }
      break;
    }
    case 'display_data':
      outputs = [...outputs, { output_type: 'display_data', data: content.data ?? {}, metadata: content.metadata ?? {} }];
      break;
    case 'execute_result':
      outputs = [
        ...outputs,
        { output_type: 'execute_result', data: content.data ?? {}, metadata: content.metadata ?? {}, execution_count: content.execution_count ?? null },
      ];
      break;
    case 'error':
      outputs = [...outputs, { output_type: 'error', ename: content.ename ?? '', evalue: content.evalue ?? '', traceback: content.traceback ?? [] }];
      break;
    case 'clear_output':
      return content.wait ? { outputs, clearOnNext: true } : { outputs: [], clearOnNext: false };
    default:
      return state;
  }
  return { outputs, clearOnNext };
}

export interface KernelHooks {
  /** 셀의 지금 코드(실행할 때 읽는다). */
  code(key: string): string | undefined;
  outputs(key: string): Json[];
  setOutputs(key: string, outputs: Json[]): void;
  setCount(key: string, count: number | null): void;
  setRunning(key: string, running: boolean): void;
  setStatus(status: KernelStatus): void;
  onError(message: string): void;
}

/** display_id는 파일에 쓰지 않는 표시(transient)다. 같은 출력을 다시 찾으려고 화면 쪽에만 붙인다(JSON에 안 나간다). */
function markDisplay(o: Json, id: string): Json {
  Object.defineProperty(o, '__display', { value: id, enumerable: false });
  return o;
}

export type KernelStatus = 'off' | 'starting' | 'idle' | 'busy' | 'dead';

/** 노트북 탭 하나의 커널. 처음 실행할 때 띄운다. */
export class NotebookKernel {
  private id: Promise<string> | null = null;
  private spec: KernelSpec | null = null;
  /** 실행 요청 id → 셀. */
  private readonly cells = new Map<string, string>();
  private readonly states = new Map<string, OutputState>();
  /** display_id → 그 출력을 가진 셀(update_display_data). */
  private readonly displays = new Map<string, string>();
  private disposed = false;

  constructor(
    private readonly api: KernelApi,
    private readonly cwd: string,
    private readonly hooks: KernelHooks,
  ) {}

  /** 커널을 고른다. 이미 떠 있으면 끄고, 다음 실행 때 새 커널을 띄운다. */
  choose(spec: KernelSpec): void {
    if (this.spec?.name === spec.name) return;
    this.spec = spec;
    void this.shutdown();
  }

  chosen(): KernelSpec | null {
    return this.spec;
  }

  private ensure(): Promise<string> {
    if (!this.spec) return Promise.reject(new Error('no kernel'));
    this.id ??= (async () => {
      this.hooks.setStatus('starting');
      try {
        const id = await this.api.start(this.spec!, this.cwd, (e) => this.onEvent(e));
        if (this.disposed) void this.api.shutdown(id).catch(() => undefined);
        this.hooks.setStatus('idle');
        return id;
      } catch (e) {
        this.id = null;
        this.hooks.setStatus('off');
        throw e;
      }
    })();
    return this.id;
  }

  /** 셀들을 차례로 실행한다(커널이 받은 차례로 돈다). */
  async run(keys: string[]): Promise<void> {
    if (!keys.length) return;
    let id: string;
    try {
      id = await this.ensure();
    } catch (e) {
      this.hooks.onError(e instanceof Error ? e.message : String((e as { message?: unknown })?.message ?? e));
      return;
    }
    for (const key of keys) {
      const code = this.hooks.code(key);
      if (code === undefined) continue;
      this.states.set(key, { outputs: [], clearOnNext: false });
      this.hooks.setOutputs(key, []);
      this.hooks.setRunning(key, true);
      try {
        const msg = await this.api.execute(id, code);
        this.cells.set(msg, key);
      } catch (e) {
        this.hooks.setRunning(key, false);
        this.hooks.onError(String((e as { message?: unknown })?.message ?? e));
        return;
      }
    }
  }

  private onEvent(e: KernelEvent): void {
    if (e.kind === 'exit') {
      this.id = null;
      for (const key of this.cells.values()) this.hooks.setRunning(key, false);
      this.cells.clear();
      this.hooks.setStatus('dead');
      return;
    }
    const content = e.content ?? {};
    if (e.kind === 'iopub' && e.msgType === 'status') {
      const s = content.execution_state;
      if (s === 'busy' || s === 'idle') this.hooks.setStatus(s);
      return;
    }
    const key = e.parentId ? this.cells.get(e.parentId) : undefined;
    if (e.kind === 'reply') {
      if (e.msgType === 'execute_reply' && key) {
        this.hooks.setRunning(key, false);
        this.cells.delete(e.parentId!);
      }
      return;
    }
    if (e.msgType === 'update_display_data') {
      const id = (content.transient as Json | undefined)?.display_id;
      const owner = typeof id === 'string' ? this.displays.get(id) : undefined;
      if (!owner) return;
      const next = this.hooks.outputs(owner).map((o) =>
        (o as { __display?: unknown }).__display === id ? markDisplay({ ...o, data: content.data ?? {}, metadata: content.metadata ?? {} }, String(id)) : o,
      );
      this.hooks.setOutputs(owner, next);
      return;
    }
    if (!key) return;
    if (e.msgType === 'execute_input') {
      const n = content.execution_count;
      this.hooks.setCount(key, typeof n === 'number' ? n : null);
      return;
    }
    const before = this.states.get(key) ?? { outputs: this.hooks.outputs(key), clearOnNext: false };
    const after = applyIopub(before, e.msgType ?? '', content);
    if (after === before) return;
    const id = (content.transient as Json | undefined)?.display_id;
    if (typeof id === 'string' && after.outputs.length > before.outputs.length) {
      this.displays.set(id, key);
      markDisplay(after.outputs[after.outputs.length - 1], id);
    }
    this.states.set(key, after);
    this.hooks.setOutputs(key, after.outputs);
  }

  async interrupt(): Promise<void> {
    if (this.id) await this.api.interrupt(await this.id).catch(() => undefined);
  }

  async restart(): Promise<void> {
    if (!this.id) return;
    const id = await this.id;
    this.hooks.setStatus('starting');
    for (const key of this.cells.values()) this.hooks.setRunning(key, false);
    this.cells.clear();
    try {
      await this.api.restart(id);
      this.hooks.setStatus('idle');
    } catch (e) {
      this.id = null;
      this.hooks.setStatus('dead');
      this.hooks.onError(String((e as { message?: unknown })?.message ?? e));
    }
  }

  async shutdown(): Promise<void> {
    const pending = this.id;
    this.id = null;
    for (const key of this.cells.values()) this.hooks.setRunning(key, false);
    this.cells.clear();
    this.hooks.setStatus('off');
    if (pending) await this.api.shutdown(await pending.catch(() => '')).catch(() => undefined);
  }

  dispose(): void {
    this.disposed = true;
    void this.shutdown();
  }
}
