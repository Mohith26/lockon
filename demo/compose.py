"""Compose the Lock-On demo video from lockon-demo output.
usage: compose.py DEMO_DIR OUT.mp4 [--frames a,b,c --png OUTDIR]  (test mode renders single PNGs)
Overlay drawing mirrors ios/LockOn/Sources/TrackingView.swift (sizes in points x3 for a 1206 px wide screen)."""
import json, math, sys, os, subprocess, datetime
import numpy as np
from PIL import Image, ImageDraw, ImageFont, ImageFilter

D = sys.argv[1]; OUT = sys.argv[2]
test = None
if '--frames' in sys.argv:
    test = [int(x) for x in sys.argv[sys.argv.index('--frames') + 1].split(',')]
    PNG = sys.argv[sys.argv.index('--png') + 1]
meta = json.load(open(f'{D}/meta.json'))
L = [json.loads(l) for l in open(f'{D}/frames.jsonl')]
DW, DH = meta['display']; SW, SH = meta['sensor']; S = meta['scale']
W, H = 1206, 2622; Y0 = 520; PT = 3.0
FPS = meta['vfps']

def font(name, size, var):
    f = ImageFont.truetype(f'/System/Library/Fonts/{name}.ttf', int(size)); f.set_variation_by_name(var); return f
F = {
    'cap': font('SFNS', 12 * PT, 'Regular'), 'capb': font('SFNS', 12 * PT, 'Bold'), 'cap2': font('SFNS', 11 * PT, 'Regular'),
    'sub': font('SFNS', 15 * PT, 'Bold'), 'mono': font('SFNSMono', 12 * PT, 'Regular'), 'mono2': font('SFNSMono', 11 * PT, 'Regular'),
    'big': font('SFNSRounded', 44 * PT, 'Bold'), 'big2': font('SFNSRounded', 34 * PT, 'Bold'), 't3': font('SFNS', 20 * PT, 'Regular'),
    'callout': font('SFNS', 16 * PT, 'Regular'), 'pill': font('SFNS', 12 * PT, 'Bold'), 'title': font('SFNS', 22 * PT, 'Bold'),
    'heavy': font('SFNSRounded', 64 * PT, 'Heavy'), 'monob': font('SFNSMono', 16 * PT, 'Bold'), 'h1': font('SFNS', 30 * PT, 'Heavy'),
    'body': font('SFNS', 15 * PT, 'Regular'),
}
WHITE = (255, 255, 255); DIM = (153, 153, 153); STAR = (77, 255, 102); TGT = (51, 230, 255); ACC = (255, 140, 26)
STATE = {'TRACK': (52, 199, 89), 'ACQUIRE': (255, 214, 10), 'SEARCH': (51, 204, 255), 'LOST': (255, 59, 48)}

def to_disp(u, v):
    return ((SH - 1 - v) * S, u * S + Y0)

def az_tree(az):
    a = np.radians(az)
    return 2.2 + 1.6 * np.sin(3 * a + 0.4) + 1.3 * np.abs(np.sin(11 * a)) + 0.6 * np.sin(29 * a) + 2.5 * np.clip(np.sin(2 * a - 1.0), 0, None) ** 6

def sky(d):
    gx, gy = d['grid']
    el = np.array(d['el_grid'], float).reshape(gy, gx); az = np.radians(np.array(d['az_grid'], float).reshape(gy, gx))
    up = lambda a: np.asarray(Image.fromarray(a.astype(np.float32), 'F').resize((DW, DH), Image.BILINEAR))
    elf = up(el); azf = np.degrees(np.arctan2(up(np.sin(az)), up(np.cos(az))))
    g = np.fromfile(f"{D}/f{d['i']:05d}.gray", np.uint8).reshape(DH, DW).astype(np.float32)
    x = np.clip((elf - 0) / 60.0, 0, 1)[..., None]
    top = np.array([7, 10, 24], np.float32); hor = np.array([52, 50, 66], np.float32)
    col = hor * (1 - x) ** 1.6 + top * (1 - (1 - x) ** 1.6)
    st = np.clip(g - 23.0, 0, None) / 232.0
    core = np.power(st, 0.45) * 300.0
    glow = np.asarray(Image.fromarray((np.clip(st * 10, 0, 1) * 255).astype(np.uint8)).filter(ImageFilter.GaussianBlur(5)), np.float32) * 3.2
    col = col + (core + glow)[..., None] * np.array([0.95, 0.97, 1.0])
    trees = elf < az_tree(azf)
    col[trees] = np.array([5, 6, 9])
    return Image.fromarray(np.clip(col, 0, 255).astype(np.uint8))

def pill(dr, x, y, text, fg, bg, outline=None):
    tw = dr.textlength(text, font=F['pill']); h = 30 * 2.1; w = tw + 20 * PT
    dr.rounded_rectangle([x, y, x + w, y + h], radius=h / 2, fill=bg, outline=outline, width=3 if outline else 0)
    dr.text((x + 10 * PT, y + h / 2), text, font=F['pill'], fill=fg, anchor='lm'); return x + w

def dashed_circle(dr, c, r, col, w, dash=15, gap=12):
    n = max(8, int(2 * math.pi * r / (dash + gap)))
    for k in range(n):
        a0 = 360 * k / n; a1 = a0 + 360 * dash / (dash + gap) / n
        dr.arc([c[0] - r, c[1] - r, c[0] + r, c[1] + r], a0, a1, fill=col, width=w)

def mix(c, a, bg=(0, 0, 0)):
    return tuple(int(bg[i] * (1 - a) + c[i] * a) for i in range(3))

first_track = next((d['tv'] for d in L if d['r'].get('state') == 'TRACK'), None)

def frame(d):
    img = Image.new('RGB', (W, H), (0, 0, 0))
    img.paste(sky(d), (0, Y0))
    ov = Image.new('RGBA', (W, H), (0, 0, 0, 0)); dr = ImageDraw.Draw(ov)
    r = d['r'] or {}; g = d['g'] or {}; ft = r.get('target') or {}; gt = g.get('target') or {}
    cx, cy = W / 2, Y0 + DH / 2
    # reticle
    for (a, b) in [((-18, 0), (-6, 0)), ((6, 0), (18, 0)), ((0, -18), (0, -6)), ((0, 6), (0, 18))]:
        dr.line([cx + a[0] * PT, cy + a[1] * PT, cx + b[0] * PT, cy + b[1] * PT], fill=(255, 255, 255, 150), width=3)
    for s_ in r.get('matched_stars') or []:
        p = to_disp(s_['px'], s_['py']); rr = 7 * PT
        dr.ellipse([p[0] - rr, p[1] - rr, p[0] + rr, p[1] + rr], outline=STAR + (255,), width=4)
    for l in g.get('labels') or []:
        if not l.get('name'): continue
        p = to_disp(l['px'], l['py'])
        if -50 < p[0] < W + 50 and Y0 - 50 < p[1] < Y0 + DH:
            dr.text((p[0] + 10 * PT, p[1] - 10 * PT), l['name'], font=F['cap2'], fill=STAR + (230,), anchor='lm')
    name = gt.get('name') or ft.get('name') or 'CSS (TIANHE)'
    pp = None
    if ft.get('on_image') and ft.get('pred_px') is not None: pp = to_disp(ft['pred_px'], ft['pred_py'])
    elif gt.get('px') is not None: pp = to_disp(gt['px'], gt['py'])
    on = pp is not None and gt.get('in_front', True) and 0 <= pp[0] <= W and Y0 <= pp[1] <= Y0 + DH
    if on:
        rad = max(14 * PT, (ft.get('search_radius_px') or 0) * S) if ft.get('on_image') else 18 * PT
        dashed_circle(dr, pp, rad, TGT + (255,), 5)
        dr.text((pp[0] + rad + 4 * PT, pp[1]), name, font=F['capb'], fill=TGT + (255,), anchor='lm')
        if ft.get('found') and ft.get('obs_px') is not None:
            o = to_disp(ft['obs_px'], ft['obs_py'])
            dr.line([pp, o], fill=(255, 214, 10, 255), width=5)
            dr.line([o[0] - 14 * PT, o[1], o[0] + 14 * PT, o[1]], fill=WHITE + (255,), width=6)
            dr.line([o[0], o[1] - 14 * PT, o[0], o[1] + 14 * PT], fill=WHITE + (255,), width=6)
            dr.ellipse([o[0] - 9 * PT, o[1] - 9 * PT, o[0] + 9 * PT, o[1] + 9 * PT], outline=WHITE + (255,), width=3)
            if first_track is not None and 0 <= d['tv'] - first_track < 0.6:   # lock "tap"
                k = (d['tv'] - first_track) / 0.6; rr = (14 + 50 * k) * PT
                dr.ellipse([o[0] - rr, o[1] - rr, o[0] + rr, o[1] + rr], outline=STATE['TRACK'] + (int(255 * (1 - k)),), width=8)
    elif pp is not None or gt:
        dx, dy = (pp[0] - cx, pp[1] - cy) if pp else (0, -1)
        if gt.get('in_front') is False: dx, dy = -dx, -dy
        n = max(1e-6, math.hypot(dx, dy)); dx, dy = dx / n, dy / n
        m = 60 * PT / 3 * 3
        tx = (W / 2 - m) / abs(dx) if dx else 1e9; ty = (DH / 2 - m - 80) / abs(dy) if dy else 1e9
        t = min(tx, ty); tip = (cx + dx * t, cy + dy * t); a = math.atan2(dy, dx); L_ = 16 * PT
        dr.polygon([(tip[0] + math.cos(a) * L_, tip[1] + math.sin(a) * L_), (tip[0] + math.cos(a + 2.5) * L_, tip[1] + math.sin(a + 2.5) * L_),
                    (tip[0] + math.cos(a - 2.5) * L_, tip[1] + math.sin(a - 2.5) * L_)], fill=TGT + (255,))
        off = f"Turn {gt['off_deg']:.0f}°" if gt.get('off_deg') is not None else 'Turn'
        dr.multiline_text((tip[0] - math.cos(a) * 40 * PT, tip[1] - math.sin(a) * 40 * PT), f"{name}\n{off}", font=F['capb'], fill=TGT + (255,), anchor='mm', align='center')
    # --- top HUD
    dr.rectangle([0, 0, W, Y0], fill=(0, 0, 0, 255))
    dr.text((W / 2, 70), 'SIMULATED PASS · synthetic sky · real Lock-On engine', font=F['cap'], fill=ACC + (255,), anchor='mm')
    y = 150
    dr.ellipse([36, y, 36 + 66, y + 66], fill=(40, 40, 40, 255)); dr.line([56, y + 20, 82, y + 46], fill=WHITE, width=5); dr.line([82, y + 20, 56, y + 46], fill=WHITE, width=5)
    st = r.get('state') or g.get('state') or 'SEARCH'
    lab = st
    if st == 'ACQUIRE' and (ft.get('acq_hits') or 0) > 0: lab = f"CONFIRMING MOTION {min(ft['acq_hits'], 4)}/4"
    sc = STATE.get(st, (150, 150, 150))
    x = pill(dr, 120, y + 2, lab, sc + (255,), mix(sc, 0.22) + (255,), sc + (255,))
    sv = r.get('solve') or {}
    x = pill(dr, x + 24, y + 2, f"Stars ✓ {sv.get('matched', 0)}" if sv.get('ok') else 'Compass', WHITE + (255,), (mix(STAR, 0.25) if sv.get('ok') else (60, 60, 60)) + (255,))
    dr.ellipse([W - 170, y + 26, W - 140, y + 56], fill=(255, 40, 60, 255))
    for k in range(3):
        yy = y + 18 + k * 15; dr.line([W - 110, yy, W - 50, yy], fill=WHITE, width=4); kx = [W - 95, W - 65, W - 85][k]; dr.ellipse([kx - 7, yy - 7, kx + 7, yy + 7], fill=WHITE)
    y = 250
    dr.rounded_rectangle([24, y, W - 24, y + 150], radius=30, fill=(18, 18, 18, 255))
    dr.text((54, y + 22), name, font=F['sub'], fill=WHITE)
    if gt:
        dr.text((54, y + 84), f"az {gt.get('az', 0):.1f}° el {gt.get('el', 0):.1f}° · {gt.get('range_km', 0):.0f} km · {'sunlit' if gt.get('sunlit') else 'in shadow'}", font=F['mono'], fill=WHITE)
        dr.text((W - 54, y + 40), 'Above horizon' if gt.get('el', 0) > 0 else 'Below horizon', font=F['capb'], fill=WHITE, anchor='rm')
    ce = r.get('compass_err_deg', g.get('compass_err_deg')); he = r.get('heading_err_deg', g.get('heading_err_deg'))
    if ce is not None:
        dr.text((36, 455), f"Compass off by {ce:.1f}°", font=F['capb'], fill=WHITE, anchor='lm')
        if he is not None: dr.text((36 + dr.textlength(f"Compass off by {ce:.1f}°", font=F['capb']) + 24, 455), f"(heading {he:+.1f}°)", font=F['cap'], fill=WHITE, anchor='lm')
    # --- bottom HUD
    yb = Y0 + DH + 40
    dr.rectangle([0, Y0 + DH, W, H], fill=(0, 0, 0, 255))
    if ft.get('found') and ft.get('resid_deg') is not None:
        t1 = f"{ft['resid_deg']:.2f}°"; dr.text((40, yb + 130), t1, font=F['big'], fill=WHITE, anchor='ls')
        dr.text((40 + dr.textlength(t1, font=F['big']) + 18, yb + 130), 'off', font=F['t3'], fill=WHITE, anchor='ls')
    elif gt.get('off_deg') is not None:
        t1 = f"{gt['off_deg']:.1f}°"; dr.text((40, yb + 120), t1, font=F['big2'], fill=WHITE, anchor='ls')
        dr.text((40 + dr.textlength(t1, font=F['big2']) + 18, yb + 120), 'from centre', font=F['callout'], fill=WHITE, anchor='ls')
    lk = r.get('lock') or {}
    if ft.get('cross_deg') is not None and ft.get('along_deg') is not None:
        dr.text((W - 40, yb + 50), f"cross {ft['cross_deg']:+.3f}°  along {ft['along_deg']:+.3f}°", font=F['mono2'], fill=WHITE, anchor='rs')
    if (lk.get('frames') or 0) > 0:
        dr.text((W - 40, yb + 100), f"tracked {lk.get('tracked_pct', 0):.0f}% · {lk.get('track_seconds', 0):.0f}s · med {lk.get('median_resid_deg') or 0:.3f}°", font=F['mono2'], fill=WHITE, anchor='rs')
    info = f"{meta['engine_fps']:.1f} fps {meta['exposure']:.2f}s ISO 3,200 focus 0.90"
    dr.text((40, yb + 190), info, font=F['mono2'], fill=DIM)
    dr.text((W - 40, yb + 190), f"{r.get('n_blobs', 0)} blobs {r.get('proc_ms', 0):.0f} ms", font=F['mono2'], fill=DIM, anchor='ra')
    img.paste(ov, (0, 0), ov)
    return img

def card_intro():
    img = Image.new('RGB', (W, H), (0, 0, 0)); dr = ImageDraw.Draw(img)
    p = meta['pass']; t = datetime.datetime.fromtimestamp(p['rise_unix'], datetime.timezone(datetime.timedelta(hours=-6)))
    tm = datetime.datetime.fromtimestamp(p['max_unix'], datetime.timezone(datetime.timedelta(hours=-6)))
    y = 900
    dr.text((W / 2, y), 'LOCK-ON', font=F['h1'], fill=ACC, anchor='mm')
    dr.text((W / 2, y + 140), 'Simulated pass', font=F['title'], fill=WHITE, anchor='mm')
    dr.text((W / 2, y + 260), f"{p['name']}  ·  Cypress, TX", font=F['body'], fill=WHITE, anchor='mm')
    dr.text((W / 2, y + 330), f"{tm.strftime('%a %b %d, %-I:%M %p')} CST  ·  max {p['max_el']:.0f}°", font=F['body'], fill=DIM, anchor='mm')
    lines = ['Sky rendered from the star catalog and the', "station's published orbit. Every overlay is", 'computed live by the Lock-On engine.']
    for k, l in enumerate(lines): dr.text((W / 2, y + 480 + k * 60), l, font=F['cap'], fill=DIM, anchor='mm')
    return img

def card_summary(last_img):
    lk = L[-1]['r']['lock']; g = L[-1]['g']['target']
    bg = last_img.filter(ImageFilter.GaussianBlur(18)); bg = Image.blend(bg, Image.new('RGB', bg.size), 0.55)
    dr = ImageDraw.Draw(bg); x0, y0, x1, y1 = 60, 700, W - 60, 1900
    dr.rounded_rectangle([x0, y0, x1, y1], radius=60, fill=(14, 14, 14), outline=mix(ACC, 0.4), width=3)
    p = 60; x = x0 + p; y = y0 + p
    dr.text((x, y + 20), 'LOCK-ON', font=F['capb'], fill=ACC, anchor='lm')
    tm = datetime.datetime.fromtimestamp(meta['pass']['max_unix'], datetime.timezone(datetime.timedelta(hours=-6)))
    dr.text((x1 - p, y + 20), tm.strftime('%b %d, %Y at %-I:%M %p') + '  (simulated)', font=F['cap'], fill=DIM, anchor='rm')
    dr.text((x, y + 100), meta['pass']['name'], font=F['title'], fill=WHITE, anchor='lm')
    m = f"{lk['median_resid_deg']:.2f}°"
    dr.text((x, y + 340), m, font=F['heavy'], fill=WHITE, anchor='ls')
    dr.text((x + dr.textlength(m, font=F['heavy']) + 24, y + 340), 'median off', font=F['body'], fill=DIM, anchor='ls')
    dr.text((x, y + 400), 'Measured satellite position vs. its published orbit', font=F['cap'], fill=DIM, anchor='lm')
    solves = [d['r'].get('solve') or {} for d in L if d.get('engine_frame')]
    nm = sorted(s.get('matched', 0) for s in solves if s.get('ok')); rms = sorted(s.get('rms_arcsec') for s in solves if s.get('ok') and s.get('rms_arcsec'))
    ce = next((d['r'].get('compass_err_deg') for d in reversed(L) if d['r'].get('compass_err_deg') is not None), None)
    stats = [('Cross-track', f"{lk['median_abs_cross_deg']:.3f}°"), ('Along-track', f"{lk['median_abs_along_deg']:.3f}°"),
             ('Tracked', f"{lk['tracked_pct']:.0f}%"), ('Track time', f"{lk['track_seconds']:.0f} s"),
             ('Stars matched', f"{nm[len(nm)//2]}" if nm else '--'), ('Compass error', f"{ce:.1f}°" if ce is not None else '--'),
             ('Star fit', f"{rms[len(rms)//2]:.0f}″" if rms else '--'), ('Frames', f"{lk['frames']}")]
    for k, (a, b) in enumerate(stats):
        cx_ = x + (k % 2) * 500; cy_ = y + 500 + (k // 2) * 140
        dr.text((cx_, cy_), a, font=F['cap2'], fill=DIM); dr.text((cx_, cy_ + 42), b, font=F['monob'], fill=WHITE)
    km = math.radians(lk['median_abs_along_deg']) * g['range_km']
    note = [f"In this simulation the station flies {meta['lead_s']:.2f} s ahead of its", f"published orbit. Lock-On measured {lk['median_abs_along_deg']:.2f}° along-track,",
            f"about {km:.1f} km at {g['range_km']:.0f} km range."]
    for k, l in enumerate(note): dr.text((W / 2, y1 + 90 + k * 54), l, font=F['cap'], fill=WHITE, anchor='mm')
    return bg

if test:
    os.makedirs(PNG, exist_ok=True)
    for i in test: frame(L[i]).save(f'{PNG}/t{i:05d}.jpg', quality=88)
    card_intro().save(f'{PNG}/intro.jpg'); card_summary(frame(L[-1])).save(f'{PNG}/summary.jpg')
    sys.exit()
ff = subprocess.Popen(['/opt/homebrew/bin/ffmpeg', '-loglevel', 'error', '-y', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-s', f'{W}x{H}', '-r', str(FPS), '-i', '-',
                       '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-crf', '20', '-preset', 'medium', '-movflags', '+faststart', OUT], stdin=subprocess.PIPE)
intro = card_intro(); first = frame(L[0])
for k in range(int(3.0 * FPS)): ff.stdin.write(intro.tobytes())
for k in range(int(0.6 * FPS)): ff.stdin.write(Image.blend(intro, first, k / (0.6 * FPS)).tobytes())
last = None
for n_, d in enumerate(L):
    last = frame(d); ff.stdin.write(last.tobytes())
    if n_ % 150 == 0: print('frame', n_, len(L), flush=True)
summ = card_summary(last)
for k in range(int(0.6 * FPS)): ff.stdin.write(Image.blend(last, summ, k / (0.6 * FPS)).tobytes())
for k in range(int(6.0 * FPS)): ff.stdin.write(summ.tobytes())
ff.stdin.close(); ff.wait(); print('wrote', OUT)
