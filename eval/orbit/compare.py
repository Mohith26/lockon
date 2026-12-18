"""Score eval/orbit/ours.json (Lock-On) against Skyfield (independent SGP4, TEME->ITRS, JPL DE421 Sun).
usage: python compare.py [ours.json]  -> prints table, writes eval/orbit/results.json"""
import json, math, sys, os
import numpy as np
from skyfield.api import load, wgs84, EarthSatellite, Star
from skyfield.framelib import itrs

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.join(HERE, '..', '..')
ours = json.load(open(sys.argv[1] if len(sys.argv) > 1 else os.path.join(HERE, 'ours.json')))
ts = load.timescale()
eph = load(os.path.join(HERE, 'de421.bsp')) if os.path.exists(os.path.join(HERE, 'de421.bsp')) else load('de421.bsp')
sun, earth = eph['sun'], eph['earth']
gp = {o['NORAD_CAT_ID']: o for o in json.load(open(os.path.join(ROOT, 'data/gp.json')))}
sats = {n: EarthSatellite.from_omm(ts, gp[n]) for n in ours['sample']}
SITES = {'durham': wgs84.latlon(35.99, -78.90, 100.0), 'sydney': wgs84.latlon(-33.87, 151.21, 30.0), 'tromso': wgs84.latlon(69.65, 18.96, 10.0)}
R = {}
def pct(a, p): return float(np.percentile(a, p)) if len(a) else float('nan')
def T(u): return ts.from_datetime(__import__('datetime').datetime.fromtimestamp(u, __import__('datetime').timezone.utc))

# ---------- 1. look angles + 3. sunlit/visible
ang_err, rng_err, sl_dis, sl_tot, sl_near, sunel_err, err_rows = [], [], 0, 0, 0, [], []
for norad, site, t, az, el, rkm, sunlit, sun_el in ours['looks']:
    s, o = sats[norad], SITES[site]
    tt = T(t)
    topo = (s - o).at(tt)
    alt, azs, dist = topo.altaz()
    se = (earth + o).at(tt).observe(sun).apparent().altaz()[0].degrees
    sunel_err.append(abs(se - sun_el))
    if el is None:
        err_rows.append((norad, site, t, 'ours None')); continue
    a1, e1, a2, e2 = map(math.radians, (az, el, azs.degrees, alt.degrees))
    c = math.sin(e1) * math.sin(e2) + math.cos(e1) * math.cos(e2) * math.cos(a1 - a2)
    ang_err.append(math.degrees(math.acos(max(-1, min(1, c)))) * 3600)
    rng_err.append(abs(dist.km - rkm) * 1000)
    # sunlit: exclude +/-5 s of a transition
    g = s.at(tt)
    sf = bool(g.is_sunlit(eph))
    near = bool(s.at(T(t - 5)).is_sunlit(eph)) != sf or bool(s.at(T(t + 5)).is_sunlit(eph)) != sf
    if near: sl_near += 1; continue
    sl_tot += 1
    if sf != sunlit: sl_dis += 1
R['look'] = {'n': len(ang_err), 'sats': len(sats), 'p50_arcsec': pct(ang_err, 50), 'p99_arcsec': pct(ang_err, 99), 'max_arcsec': max(ang_err),
             'p99_range_m': pct(rng_err, 99), 'max_range_m': max(rng_err), 'ours_none': len(err_rows)}
R['sunlit'] = {'n': sl_tot, 'disagree': sl_dis, 'excluded_within_5s': sl_near}
R['sun_el_vs_de421'] = {'n': len(sunel_err), 'p99_deg': pct(sunel_err, 99), 'max_deg': max(sunel_err)}

# ---------- 2. passes vs find_events (24 h)
t0 = ours['t_pass0']; t1 = t0 + 86400
def ref_passes(s, o, thr):
    t, ev = s.find_events(o, T(t0), T(t1), altitude_degrees=thr)
    out, cur = [], None
    for ti, e in zip(t, ev):
        u = ti.utc_datetime().timestamp()
        if e == 0: cur = {'rise': u}
        elif e == 1 and cur is not None: cur['max'] = u; cur['max_el'] = (s - o).at(ti).altaz()[0].degrees
        elif e == 2 and cur is not None and 'max' in cur: cur['set'] = u; out.append(cur); cur = None
    return out
by = {}
for p in ours['passes']: by.setdefault((p['norad'], p['site'], p['mode']), []).append(p)
stats = {}
for mode in ('all0', 'all10', 'dark10'):
    rise_e, set_e, max_e, el_e, missed, extra, nref = [], [], [], [], [], 0, 0
    vis_dis, vis_n, vis_boundary = 0, 0, 0
    for site, o in SITES.items():
        for n, s in sats.items():
            ref = ref_passes(s, o, 0.0)
            mine = by.get((n, site, mode), [])
            used = set()
            for r in ref:
                if r['rise'] < t0 + 1800 or r['set'] > t1 - 1800: continue  # edge passes
                if mode != 'all0' and r['max_el'] < 10.0: continue
                if mode == 'dark10':
                    # only passes that overlap a dark window are expected
                    tm = T(r['max']); se = (earth + o).at(tm).observe(sun).apparent().altaz()[0].degrees
                    if se > -6.0: 
                        # might still overlap dark at rise/set; accept either way (not counted as missed)
                        m = [i for i, p in enumerate(mine) if abs(p['max'] - r['max']) < 120]
                        used.update(m); continue
                nref += 1
                m = [i for i, p in enumerate(mine) if abs(p['max'] - r['max']) < 120]
                if not m:
                    missed.append((n, site, round(r['max_el'], 2), r['set'] - r['rise'])); continue
                p = mine[m[0]]; used.add(m[0])
                rise_e.append(abs(p['rise'] - r['rise'])); set_e.append(abs(p['set'] - r['set']))
                max_e.append(abs(p['max'] - r['max'])); el_e.append(abs(p['max_el'] - r['max_el']))
                # visible flag check: sunlit & sun<-6 & el>=10 sampled every 1 s from skyfield
                if mode != 'all0':
                    ts_ = np.arange(r['rise'], r['set'], 1.0)
                    tv = ts.from_datetimes([__import__('datetime').datetime.fromtimestamp(u, __import__('datetime').timezone.utc) for u in ts_])
                    alt = (s - o).at(tv).altaz()[0].degrees
                    sl = s.at(tv).is_sunlit(eph)
                    sel = (earth + o).at(tv).observe(sun).apparent().altaz()[0].degrees
                    v = np.any((alt >= 10) & sl & (sel < -6))
                    vis_n += 1
                    if bool(v) != bool(p['visible']):
                        nvis = int(np.sum((alt >= 10) & sl & (sel < -6)))  # seconds visible per reference (1 s grid)
                        if nvis <= 5: vis_boundary += 1   # whole window within 5 s of a transition: exempt per bar
                        else: vis_dis += 1
            extra += sum(1 for i, p in enumerate(mine) if i not in used and t0 + 1800 < p['rise'] and p['set'] < t1 - 1800 and (mode == 'all0' or p['max_el'] >= 10.2))
    stats[mode] = {'ref_passes': nref, 'missed': len(missed), 'missed_examples': missed[:8], 'extra': extra,
                   'rise_p99_s': pct(rise_e, 99), 'rise_max_s': max(rise_e) if rise_e else None, 'set_p99_s': pct(set_e, 99), 'set_max_s': max(set_e) if set_e else None,
                   'culm_p99_s': pct(max_e, 99), 'culm_max_s': max(max_e) if max_e else None, 'maxel_p99_deg': pct(el_e, 99), 'maxel_max_deg': max(el_e) if el_e else None,
                   'visible_flag_n': vis_n, 'visible_flag_disagree': vis_dis, 'visible_flag_boundary_le5s': vis_boundary}
R['passes'] = stats

# ---------- 4. astro: sun RA/Dec, GMST, star alt/az
sun_err, gmst_err, star_err, star_err_refr = [], [], [], []
for row in ours['astro']:
    tt = T(row['t'])
    ra, dec, _ = earth.at(tt).observe(sun).apparent().radec(epoch='date')
    a1, d1, a2, d2 = map(math.radians, (row['sun_ra'], row['sun_dec'], ra.degrees, dec.degrees))
    sun_err.append(math.degrees(math.acos(min(1, math.sin(d1) * math.sin(d2) + math.cos(d1) * math.cos(d2) * math.cos(a1 - a2)))))
    gmst_err.append(abs(((row['gmst_deg'] - tt.gmst * 15 + 180) % 360) - 180) * 3600)
    names = {'Sirius': (101.287155, -16.716116), 'Vega': (279.234735, 38.783689), 'Polaris': (37.954561, 89.264109), 'Canopus': (95.987958, -52.695661), 'Arcturus': (213.9153, 19.18241), 'Rigel': (78.634467, -8.201638)}
    for site, name, az, el, elr, refr in row['stars']:
        st = Star(ra_hours=names[name][0] / 15, dec_degrees=names[name][1])
        app = (earth + SITES[site]).at(tt).observe(st).apparent()
        alt, azs, _ = app.altaz()
        if alt.degrees < 10: continue
        a1, e1, a2, e2 = map(math.radians, (az, el, azs.degrees, alt.degrees))
        star_err.append(math.degrees(math.acos(min(1, math.sin(e1) * math.sin(e2) + math.cos(e1) * math.cos(e2) * math.cos(a1 - a2)))) * 3600)
        altr = app.altaz(temperature_C=10, pressure_mbar=1010)[0].degrees
        star_err_refr.append(abs(refr - (altr - alt.degrees)) * 3600)
R['astro'] = {'sun_p99_deg': pct(sun_err, 99), 'sun_max_deg': max(sun_err), 'gmst_max_arcsec': max(gmst_err), 'n_star': len(star_err),
              'star_p99_arcsec_no_refr_vs_apparent': pct(star_err, 99), 'star_max_arcsec': max(star_err),
              'refraction_delta_p99_arcsec_vs_skyfield_10C_1010mb': pct(star_err_refr, 99), 'refr_el_max_arcsec': max(star_err_refr)}
R['robust'] = ours['robust']; R['speed'] = ours['speed']
json.dump(R, open(os.path.join(HERE, 'results.json'), 'w'), indent=1, default=str)
print(json.dumps(R, indent=1, default=str))
