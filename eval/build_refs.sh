#!/bin/bash
# Build reference truth for every downloaded photo (one process per image, 90 s cap each).
cd "$(dirname "$0")"
for f in raw/*.jpg; do i=$(basename $f .jpg); [ -f ref/$i.json ] && continue; timeout 90 python reference.py $i 2>&1 | grep -v "^INFO\|^$" | tail -1; done
echo ALLDONE
