// 일꾼에게 맡기는 일과 그 답.
import { findIn, replaceIn, type Hits, type Query } from './match';
import { scan, type Broken, type Format, type ScanOptions, type Sum } from './scan';
import TableWorker from './worker?worker';

export type Job =
  | { kind: 'scan'; format: Format; text: string; options: ScanOptions }
  | { kind: 'find'; format: Format; text: string; query: Query; broken: Broken | null }
  | { kind: 'replace'; format: Format; text: string; query: Query; replace: string; broken: Broken | null };

type Result = { scan: Sum[]; find: Hits; replace: { from: number; to: number; raw: string }[] };

export function run(job: Job): Result[Job['kind']] {
  if (job.kind === 'scan') return scan(job.format, job.text, job.options);
  if (job.kind === 'find') return findIn(job.format, job.text, job.query, job.broken);
  return replaceIn(job.format, job.text, job.query, job.replace, job.broken);
}

/** 일꾼 `count`명. 처음 맡길 때 띄우고, 돌아가며 맡긴다. */
export class Work {
  private readonly workers: Worker[] = [];
  private readonly waiting = new Map<number, { done: (r: never) => void; fail: (e: Error) => void }>();
  private id = 0;

  constructor(private readonly count: number) {}

  do<K extends Job['kind']>(job: Extract<Job, { kind: K }>): Promise<Result[K]> {
    return new Promise((done, fail) => {
      const id = ++this.id;
      this.waiting.set(id, { done, fail });
      const i = id % this.count;
      (this.workers[i] ??= this.start()).postMessage({ id, job });
    });
  }

  private start(): Worker {
    const worker = new TableWorker();
    worker.onmessage = ({ data }: MessageEvent<{ id: number; result?: never; error?: string }>) => {
      const w = this.waiting.get(data.id);
      this.waiting.delete(data.id);
      if (data.error === undefined) w?.done(data.result!);
      else w?.fail(new Error(data.error));
    };
    return worker;
  }

  dispose(): void {
    for (const w of this.workers) w?.terminate();
    this.workers.length = 0;
    this.waiting.clear();
  }
}
