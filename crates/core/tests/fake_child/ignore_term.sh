#!/bin/sh
# SIGTERM을 받으면 적기만 하고 끝나지 않는다.
trap 'echo TERM >> "$AB_SIGNAL_LOG"' TERM
echo READY
while :; do sleep 0.1; done
