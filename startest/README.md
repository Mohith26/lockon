# Lock-On Day 0: star test

Goal: prove a phone photo of the night sky can be "plate solved" (stars identified, exact pointing recovered).

## Shoot (outside, ~20 min)
1. Darkest spot you can get to, away from streetlights. Let eyes/phone adjust.
2. Use the **3x or 5x lens** (the star database covers 10-30 degree fields of view; the 1x lens is ~70 degrees and won't solve).
3. Brace the phone (car roof, wall, tripod). Night mode on, set it to the longest time it offers (3s+).
4. Take ~6 shots at different parts of the sky, some high up, some 30-40 degrees above the horizon. Avoid the Moon and clouds.
5. AirDrop them to the Mac (HEIC is fine).

## Solve (Mac, 2 min)
    cd ~/lockon/startest && source .venv/bin/activate
    python solve.py ~/Downloads/IMG_*.HEIC

Pass = most shots print SOLVED with 8+ stars matched.
Fail = mostly NOT SOLVED -> try 5x lens, longer exposure, darker site before giving up.
