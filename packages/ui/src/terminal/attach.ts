// 첨부 조각 전송(spec/03 5.4절 첨부). 파일 크기에 상한이 없다 — 조각으로 나눠 같은 업로드 id로 차례로 core
// `attachment.save`에 보내고, core가 이어 붙여 마지막 조각에서 제자리에 둔다. 익스텐션 세션 탭 웹뷰와 데스크톱(세션 탭 끌어 놓기·
// 새 세션 화면)이 같은 함수를 쓴다.

/** 한 조각의 원본 크기. base64로 늘어도 core 한 줄 상한(16MiB)에 넉넉히 든다. */
export const ATTACH_PART_BYTES = 4 * 1024 * 1024;

export interface AttachPart {
  dataBase64: string;
  last: boolean;
}

/** core에 보낼 조각 하나(`attachment.save`의 dataBase64·upload). 답은 저장한 경로다. */
export interface AttachSend {
  dataBase64: string;
  upload: { id: string; last: boolean };
}

/** 업로드 id — 파일 이름 한 조각에 쓸 수 있는 글자만. */
export function newUploadId(): string {
  return Date.now().toString(36) + Math.random().toString(36).slice(2, 10);
}

/**
 * 크기를 아는 파일(File·Blob)의 조각을 차례로 낸다. `read(offset, length)`는 그 구간의 base64다. 빈 파일도 빈 조각 하나를
 * 마지막으로 낸다.
 */
export function partsOf(
  size: number,
  read: (offset: number, length: number) => Promise<string>,
  partBytes = ATTACH_PART_BYTES,
): () => Promise<AttachPart> {
  let offset = 0;
  return async () => {
    const length = Math.min(partBytes, size - offset);
    const dataBase64 = await read(offset, length);
    offset += length;
    return { dataBase64, last: offset >= size };
  };
}

/** 마지막 조각까지 차례로 보내고 저장한 경로를 돌려준다. 조각 하나라도 실패하면 그 오류로 끝낸다. */
export async function sendInParts(
  next: () => Promise<AttachPart>,
  send: (part: AttachSend) => Promise<string>,
  id = newUploadId(),
): Promise<string> {
  for (;;) {
    const part = await next();
    const path = await send({ dataBase64: part.dataBase64, upload: { id, last: part.last } });
    if (part.last) return path;
  }
}
