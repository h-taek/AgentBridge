// transcript watcher 프리미티브. IO만 담당 — 파싱은 reader, 스케줄링은 manager.
//
// readJsonlIncrement: append-only jsonl을 offset부터 증분 읽어 완전한 라인만 JSON으로 파싱한다.
//   - 마지막 미완성 라인(개행 없음)은 보류: offset을 마지막 개행 다음까지만 전진(다음 호출에 합쳐 재처리).
//   - 깨진 라인(JSON.parse 실패)은 그것만 skip(전체 중단 없음 — design §F 격리 원칙).
//   - 파일이 fromOffset보다 작으면 처음부터 읽고(restarted), 위치는 0 기준으로 다시 센다.
//     fromOffset 기준으로 세면 cursor가 파일 크기 아래로 돌아오지 못해 매번 처음부터 다시 읽는다.
import { readAppendedBytes } from '../fileTail';

export interface JsonlIncrement {
  records: unknown[];
  // records[i]가 나온 라인의 시작 byte 위치(절대). atomic-read cursor-hold가 "미완 턴 시작"으로
  // cursor를 되돌릴 때 사용 — 완료된 턴 끝까지만 전진하고 미완 꼬리는 그 위치부터 다시 읽는다.
  recordOffsets: number[];
  offset: number; // 마지막 완전한 라인 다음(절대 byte). 전부 소비 시 cursor 후보.
  restarted: boolean; // 파일이 fromOffset보다 작아 처음부터 읽었다
}

export async function readJsonlIncrement(filePath: string, fromOffset: number): Promise<JsonlIncrement> {
  const { data, start } = await readAppendedBytes(filePath, fromOffset);
  const restarted = start < fromOffset;
  if (!data) return { records: [], recordOffsets: [], offset: fromOffset, restarted };

  const lastNl = data.lastIndexOf('\n');
  if (lastNl < 0) {
    // 완전한 라인 없음 — 보류(offset 미전진).
    return { records: [], recordOffsets: [], offset: fromOffset, restarted };
  }

  const completeStr = data.slice(0, lastNl + 1); // 마지막 개행 포함까지만 소비
  const consumedBytes = Buffer.byteLength(completeStr, 'utf8');
  const records: unknown[] = [];
  const recordOffsets: number[] = [];
  let pos = start; // 현재 라인 시작 byte(절대)
  for (const line of completeStr.split('\n')) {
    const lineStart = pos;
    pos += Buffer.byteLength(line, 'utf8') + 1; // +1 = '\n'
    const t = line.trim();
    if (!t) continue;
    try {
      records.push(JSON.parse(t));
      recordOffsets.push(lineStart);
    } catch {
      // 깨진 라인 skip (design §F — 하나가 깨져도 전체는 계속)
    }
  }
  return { records, recordOffsets, offset: start + consumedBytes, restarted };
}
