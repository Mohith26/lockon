//! Star catalog (Hipparcos-based table from ESA tetra3's default database, mag <= 7).
use crate::astro;
use crate::mathx::*;

#[derive(Clone, Debug)]
pub struct Star {
    pub hip: u32,
    pub mag: f32,
    pub v_j2000: V3,
}

pub struct Catalog {
    pub stars: Vec<Star>, // sorted by magnitude (brightest first)
}

pub fn star_name(hip: u32) -> Option<&'static str> {
    Some(match hip {
        32349 => "Sirius", 30438 => "Canopus", 69673 => "Arcturus", 91262 => "Vega", 24608 => "Capella",
        24436 => "Rigel", 37279 => "Procyon", 27989 => "Betelgeuse", 7588 => "Achernar", 97649 => "Altair",
        21421 => "Aldebaran", 80763 => "Antares", 65474 => "Spica", 37826 => "Pollux", 113368 => "Fomalhaut",
        102098 => "Deneb", 49669 => "Regulus", 36850 => "Castor", 25336 => "Bellatrix", 26311 => "Alnilam",
        26727 => "Alnitak", 25930 => "Mintaka", 11767 => "Polaris", 54061 => "Dubhe", 67301 => "Alkaid",
        65378 => "Mizar", 62956 => "Alioth", 53910 => "Merak", 15863 => "Mirfak", 14576 => "Algol",
        9884 => "Hamal", 27366 => "Saiph", 31681 => "Alhena", 57632 => "Denebola", 25428 => "Elnath",
        28360 => "Menkalinan", 3179 => "Schedar", 746 => "Caph", 677 => "Alpheratz", 5447 => "Mirach",
        9640 => "Almach", 107315 => "Enif", 113963 => "Markab", 113881 => "Scheat", 100453 => "Sadr",
        86032 => "Rasalhague", 72607 => "Kochab", 87833 => "Eltanin", 33579 => "Adhara", 34444 => "Wezen",
        30324 => "Mirzam", 46390 => "Alphard", 3419 => "Diphda", 14135 => "Menkar", 50583 => "Algieba",
        68702 => "Hadar", 71683 => "Rigil Kentaurus", 60718 => "Acrux", 62434 => "Mimosa", 85927 => "Shaula",
        90185 => "Kaus Australis", 92855 => "Nunki", 76267 => "Alphecca", 4427 => "Gamma Cas",
        _ => return None,
    })
}

impl Catalog {
    pub fn from_bytes(b: &[u8]) -> Catalog {
        let mut stars = Vec::new();
        if b.len() >= 12 && &b[0..6] == b"LOCAT1" {
            let n = u32::from_le_bytes(b[8..12].try_into().unwrap()) as usize;
            for i in 0..n {
                let o = 12 + i * 16;
                if o + 16 > b.len() {
                    break;
                }
                let f = |k: usize| f32::from_le_bytes(b[o + k..o + k + 4].try_into().unwrap());
                let ra = f(0) as f64;
                let dec = f(4) as f64;
                let mag = f(8);
                let hip = u32::from_le_bytes(b[o + 12..o + 16].try_into().unwrap());
                stars.push(Star { hip, mag, v_j2000: V3::new(dec.cos() * ra.cos(), dec.cos() * ra.sin(), dec.sin()) });
            }
        }
        stars.sort_by(|a, b| a.mag.partial_cmp(&b.mag).unwrap());
        Catalog { stars }
    }

    /// Apparent ENU unit vectors of all stars (index-aligned with self.stars) at time/observer.
    pub fn enu_vectors(&self, obs: &astro::Observer, unix: f64, refraction: bool) -> Vec<V3> {
        let jd = astro::jd_from_unix(unix);
        let m = obs.r_enu_ecef() * astro::r_ecef_j2000(jd);
        let vel = astro::earth_velocity_kms(jd);
        self.stars
            .iter()
            .map(|s| {
                let v = m * astro::aberrate(&s.v_j2000, &vel);
                if refraction && v.z > -0.02 {
                    astro::refract(&v)
                } else {
                    v
                }
            })
            .collect()
    }
}
