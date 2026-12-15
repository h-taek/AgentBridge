#!/bin/sh
# SIGHUP을 받으면 적고 끝난다.
trap 'echo HUP >> "$AB_SIGNAL_LOG"; exit 129' HUP
echo READY
while :; do sleep 0.1; done
