#!/bin/bash
# Rebuild references for photos that have no ref json yet (earlier 60 s timeouts) or are listed as args. 4 parallel, 180 s cap.
cd "$(dirname "$0")"
E=${LOCKON_EVAL:-$HOME/lockon/eval}
{ for f in $E/raw/*.jpg; do i=$(basename $f .jpg); [ -f $E/ref/$i.json ] || echo $i; done; for a in "$@"; do echo $a; done; } | \
  xargs -P 4 -I{} sh -c 'timeout 180 python '"$PWD"'/ref_build.py {} 2>&1 | grep -v "^INFO" | grep . | tail -1; [ -f '"$E"'/ref/{}.json ] || echo "{} NO-REF (timeout/crash)"'
echo ALLDONE
