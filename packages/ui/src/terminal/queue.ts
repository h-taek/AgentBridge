// xterm 쓰기 줄. 익스텐션 chatPanel의 TERM_QUEUE_JS와 같은 규칙이다(시험도 같은 기대값).
//   - xterm은 write를 줄에 넣고 나중에 해석하지만 reset·resize는 바로 한다. 그래서 reset·resize(sync)는 xterm에 넘긴
//     출력이 다 해석된 뒤(write 완료 콜백)에 돌리고, 그 뒤에 온 출력은 그 다음에 넣는다. 쓰기가 실패한 뒤에도 이미 넘긴
//     쓰기의 완료는 계속 센다 — 새 snapshot의 reset이 그 출력보다 먼저 돌면 snapshot 위에 옛 출력이 얹힌다.
//   - 해석을 기다리는 양이 maxParsing을 넘으면 다음 출력은 앞 출력의 해석이 끝난 뒤에 넘긴다. xterm은 기다리는 양이
//     50MB를 넘으면 write를 거절한다.
//   - write나 sync가 던지면 아직 넘기지 않은 것을 버리고 onFail로 새 snapshot을 청한다. 그 snapshot이 오기 전
//     (snapshotArrived)의 실패는 한 번으로 합친다. 복구(recovered) 없이 연달아 실패하면 redrawDelayMs부터 두 배씩 간격을
//     늘려 가며 maxRedrawDelayMs까지 청한다 — 상한 뒤에도 그 간격으로 계속 청한다(한 번 멈추면 깨진 화면이 그대로 남는다).
//   - recovered는 snapshotArrived 뒤 실패가 없었을 때만 센다. 그 snapshot의 reset·크기 바꾸기·쓰기가 실패했으면 복구가 아니다.

export interface QueueTerm {
  write(data: string | Uint8Array, done: () => void): void;
}

export interface TermQueue {
  /** `done`은 그 출력의 해석이 끝나면 부른다(실패해 버려진 출력은 부르지 않는다). */
  write(data: string | Uint8Array, done?: () => void): void;
  sync(fn: () => void): void;
  /**
   * 새 snapshot을 한 작업으로 그린다: 앞 출력의 해석이 끝난 뒤 prepare(reset·크기 맞추기), 이어 data를 쓰고, 그 해석이 끝나면
   * 복구로 세고 done을 부른다. prepare나 쓰기가 실패하면 done을 부르지 않고 다시 그리기를 청한다(snapshotArrived도 여기서 한다).
   */
  snapshot(prepare: () => void, data: string | Uint8Array, done: () => void): void;
  snapshotArrived(): void;
  recovered(): void;
}

export interface TermQueueOptions {
  maxParsing?: number;
  redrawDelayMs?: number;
  maxRedrawDelayMs?: number;
  setTimeout?: (fn: () => void, ms: number) => unknown;
}

type Op =
  | { data: string | Uint8Array; done?: () => void }
  | { sync: () => void }
  | { prepare: () => void; snapshot: string | Uint8Array; done: () => void };

export function createTermQueue(term: QueueTerm, onFail?: () => void, opts: TermQueueOptions = {}): TermQueue {
  const limit = opts.maxParsing || 8 * 1024 * 1024;
  const firstDelay = opts.redrawDelayMs || 1000;
  const maxDelay = Math.max(firstDelay, opts.maxRedrawDelayMs || 30000);
  const later = opts.setTimeout ?? ((fn: () => void, ms: number) => setTimeout(fn, ms));
  let waiting: Op[] = [];
  let parsing = 0;
  let asked = false;
  let failed = false;
  let streak = 0;
  let timer = false;

  function requestRedraw(): void {
    asked = true;
    onFail?.();
  }
  function fail(): void {
    waiting = [];
    failed = true;
    if (asked || timer) return;
    const delay = streak === 0 ? 0 : Math.min(firstDelay * 2 ** (streak - 1), maxDelay);
    streak++;
    if (delay === 0) {
      requestRedraw();
      return;
    }
    timer = true;
    later(() => {
      timer = false;
      requestRedraw();
    }, delay);
  }
  const canIssue = (size: number) => parsing === 0 || parsing + size <= limit;
  function issue(data: string | Uint8Array, done?: () => void): void {
    const size = data.length;
    parsing += size;
    try {
      term.write(data, () => {
        parsing -= size;
        done?.();
        drain();
      });
    } catch {
      parsing -= size;
      fail();
    }
  }
  function drain(): void {
    while (waiting.length > 0) {
      const op = waiting[0];
      if ('data' in op ? !canIssue(op.data.length) : parsing > 0) return;
      waiting.shift();
      if ('data' in op) {
        issue(op.data, op.done);
        continue;
      }
      if ('prepare' in op) {
        try {
          op.prepare();
        } catch {
          fail();
          return;
        }
        const finish = () => {
          if (!failed) streak = 0;
          op.done();
        };
        // 빈 snapshot은 쓸 것이 없다.
        if (op.snapshot.length === 0) finish();
        else issue(op.snapshot, finish);
        continue;
      }
      try {
        op.sync();
      } catch {
        fail();
        return;
      }
    }
  }
  return {
    write(data, done) {
      if (waiting.length === 0 && canIssue(data.length)) issue(data, done);
      else waiting.push({ data, done });
    },
    sync(fn) {
      waiting.push({ sync: fn });
      drain();
    },
    snapshot(prepare, data, done) {
      asked = false;
      failed = false;
      waiting.push({ prepare, snapshot: data, done });
      drain();
    },
    snapshotArrived() {
      asked = false;
      failed = false;
    },
    recovered() {
      if (!failed) streak = 0;
    },
  };
}
