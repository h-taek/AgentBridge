#!/bin/sh
# 앞부분(색 줄·스크롤백·대체 화면·한글)을 쓰고 READY를 알린 뒤, 한 줄을 읽고 크기를 적고 기본 화면으로 돌아가 끝난다.
printf 'env:%s|%s|%s|%s|%s\r\n' "$TERM" "$LANG" "$COLORTERM" "${AB_PLAN_VAR-unset}" "${CARGO_PKG_NAME-unset}"
printf 'cwd:%s\r\n' "$(pwd -P)"
i=0
while [ $i -lt 40 ]; do
  printf '\033[3%dmline %d\033[m\r\n' $((i % 7)) $i
  i=$((i + 1))
done
printf 'prompt$ \033[?1049h\033[H\033[2J\033[7m TOP \033[m\033[4;1H한글😀 body\033[?2004h'
printf 'READY\r\n'
read line
printf 'got:%s size:%s\r\n' "$line" "$(stty size)"
printf '\033[?1049lback on main\r\n'
