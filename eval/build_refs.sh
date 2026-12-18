#!/bin/bash
# Reference truth for every photo lacking eval/ref/NNN.json: 6 in parallel, 75 s cap each.
cd "$(dirname "$0")"
ls raw/*.jpg | xargs -n1 basename | sed 's/.jpg//' | while read i; do [ -f ref/$i.json ] || echo $i; done | \
  xargs -P 6 -I{} sh -c 'timeout 75 python ref_build.py {} 2>&1 | grep -v "^INFO" | grep . | tail -1'
echo ALLDONE
