// 웹뷰가 PTY로 보내는 입력이 사용자 입력인지 가른다. 순수 함수.
//
// 터미널(xterm)은 하니스의 질의나 포커스 변화에 스스로 응답을 만들어 input으로 흘려보낸다.
// 이런 응답이 승인 대기를 풀면 안 되므로, 응답만으로 이루어진 덩어리는 사용자 입력이 아니다.

// 터미널이 스스로 내는 응답 하나. 앞에서부터 맞춰 먹어 들어간다.
const AUTO_RESPONSES: RegExp[] = [
  /^\x1b\[[IO]/, // 포커스 보고
  /^\x1b\[\??\d+;\d+(?:;\d+)?R/, // 커서 위치 답(DECXCPR의 `?`·쪽 번호 포함)
  /^\x1b\[\?[\d;]*c/, // 장치 속성 답(주)
  /^\x1b\[>[\d;]*c/, // 장치 속성 답(보조)
  /^\x1b\[<\d+;\d+;\d+[Mm]/, // SGR 마우스 보고
  /^\x1b\[M[\s\S]{3}/, // 옛 방식 마우스 보고
  /^\x1b\[\??[\d;]*n/, // 장치 상태 답(DSR `ESC[0n`, 색 모드 `ESC[?997;Nn` 등)
  /^\x1b\[\??\d+;\d+\$y/, // 모드 질의 답(DECRQM)
  /^\x1b\][\s\S]*?(?:\x07|\x1b\\)/, // OSC 응답
  /^\x1bP[\s\S]*?\x1b\\/, // DCS 응답(XTVERSION, DECRQSS 등)
];

export function isUserInput(data: string): boolean {
  if (data.length === 0) return false;
  let rest = data;
  while (rest.length > 0) {
    const hit = AUTO_RESPONSES.map((re) => re.exec(rest)).find((m) => m !== null);
    if (!hit) return true;
    rest = rest.slice(hit[0].length);
  }
  return false;
}
