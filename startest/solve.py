"""Lock-On Day 0 star test.
Usage:  python solve.py photo1.heic [photo2.jpg ...]
Shoot with the 3x or 5x lens (the star database covers 10-30 degree fields of view).
Prints where the camera was pointing (RA/Dec/roll), how many stars matched, and solve time.
"""
import sys, math, time
from pathlib import Path
from PIL import Image, ExifTags
try:
    import pillow_heif; pillow_heif.register_heif_opener()
except ImportError:
    pass
import math as _m, numpy as np
if not hasattr(np, 'math'):
    np.math = _m  # tetra3 still calls np.math (removed in numpy 2)
import tetra3

def fov_from_exif(img):
    try:
        exif = img.getexif()
        sub = exif.get_ifd(0x8769)
        f35 = sub.get(0xA405) or exif.get(0xA405)  # FocalLengthIn35mmFilm
        if f35:
            w, h = img.size
            long_side = 36.0 if w >= h else 24.0  # horizontal FOV across image width
            return math.degrees(2 * math.atan(long_side / 2 / float(f35))), float(f35)
    except Exception:
        pass
    return None, None

t3 = tetra3.Tetra3()
for p in sys.argv[1:]:
    with Image.open(p) as im:
        fov, f35 = fov_from_exif(im)
        a = np.asarray(im.convert('I') if im.mode.startswith('I;16') else im.convert('L'), dtype=np.float32)
        a = (255 * (a - a.min()) / max(1e-6, a.max() - a.min())).astype(np.uint8)
        g = Image.fromarray(a)
        scale = 1.0
        if max(g.size) > 2000:
            scale = 2000 / max(g.size)
            g = g.resize((int(g.width * scale), int(g.height * scale)))
        kw = dict(distortion=[-.2, .1])
        if fov:
            kw.update(fov_estimate=fov, fov_max_error=fov * 0.25)
        t = time.time()
        s = t3.solve_from_image(g, **kw)
        dt = time.time() - t
    print(f"\n== {Path(p).name}  (35mm-equiv focal: {f35}, est. FOV: {fov and round(fov,1)} deg)")
    if s.get('RA') is None:
        print(f"   NOT SOLVED in {dt:.2f}s. Try: 3x/5x lens, longer exposure, darker sky, phone braced.")
    else:
        print(f"   SOLVED in {dt:.2f}s: pointing RA {s['RA']:.3f} deg, Dec {s['Dec']:.3f} deg, roll {s['Roll']:.2f} deg")
        print(f"   FOV {s['FOV']:.2f} deg, stars matched {s['Matches']}, fit error {s['RMSE']:.1f} arcsec")
