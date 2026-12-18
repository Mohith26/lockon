#!/bin/bash
# Build reference truth for every downloaded photo: 6 parallel processes, 60 s cap per image.
cd "$(dirname "$0")"
ls raw/*.jpg | xargs -n1 basename | sed 's/.jpg//' | while read i; do [ -f ref/$i.json ] || echo $i; done | \
  xargs -P 6 -I{} sh -c 'timeout 60 python ref_build.py {} 2>&1 | grep -v "^INFO" | grep . | tail -1 || echo "{} TIMEOUT"'
echo ALLDONE
