# 가짜 하니스 공용: 받은 인자를 적고, 훅 하위 명령을 부르고, transcript를 쓴다.
# AB_FAKE_ARGS   받은 인자를 한 줄에 하나씩 적을 파일(필수)
# AB_FAKE_HOOK   훅 하위 명령을 부를 실행 파일(없으면 AGENTBRIDGE_CLI). `<실행 파일> hook --agent <a> --event <e>`로 부른다
# AB_FAKE_STAY   있으면 한 턴 뒤 끝나지 않고 stdin이 닫힐 때까지 머문다(PTY로 띄울 때)
: "${AB_FAKE_ARGS:?AB_FAKE_ARGS가 없다}"
printf '%s\n' "$@" > "$AB_FAKE_ARGS"
AB_HOOK="${AB_FAKE_HOOK:-$AGENTBRIDGE_CLI}"

# 인자에서 옵션 값 하나: arg_after <옵션> "$@"
arg_after() {
  want="$1"; shift
  while [ $# -gt 0 ]; do
    if [ "$1" = "$want" ] && [ $# -gt 1 ]; then printf '%s' "$2"; return 0; fi
    shift
  done
  return 1
}

# 훅 하나: hook <agent> <event> <stdin JSON>
hook() {
  printf '%s' "$3" | "$AB_HOOK" hook --agent "$1" --event "$2" > /dev/null
}

stay() {
  if [ -n "$AB_FAKE_STAY" ]; then cat > /dev/null; fi
}
