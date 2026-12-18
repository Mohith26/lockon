//! C ABI. See include/lockon.h. Every entry point is panic-safe.
use crate::engine::{Engine, FrameIn};
use std::ffi::{c_char, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;

pub struct LoCore {
    inner: Mutex<Engine>,
}

#[repr(C)]
pub struct LoFrame {
    pub unix_time: f64,
    pub exposure_s: f64,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub fx: f64,
    pub fy: f64,
    pub cx: f64,
    pub cy: f64,
    pub r_enu_dev: [f64; 9],
    pub row_time_s: f64,
}

fn to_c(s: String) -> *mut c_char {
    CString::new(s.replace('\0', " ")).unwrap_or_default().into_raw()
}

fn err_json(msg: &str) -> *mut c_char {
    to_c(serde_json::json!({ "error": msg }).to_string())
}

fn with_core<F: FnOnce(&mut Engine) -> String>(core: *mut LoCore, f: F) -> *mut c_char {
    if core.is_null() {
        return err_json("null core");
    }
    let r = catch_unwind(AssertUnwindSafe(|| {
        let c = unsafe { &*core };
        let mut g = match c.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        f(&mut g)
    }));
    match r {
        Ok(s) => to_c(s),
        Err(_) => err_json("panic in core"),
    }
}

unsafe fn cstr<'a>(p: *const c_char) -> &'a str {
    if p.is_null() {
        ""
    } else {
        CStr::from_ptr(p).to_str().unwrap_or("")
    }
}

#[no_mangle]
pub extern "C" fn lo_core_new(catalog_bytes: *const u8, catalog_len: usize) -> *mut LoCore {
    let r = catch_unwind(|| {
        let bytes = if catalog_bytes.is_null() {
            &[][..]
        } else {
            unsafe { std::slice::from_raw_parts(catalog_bytes, catalog_len) }
        };
        Box::into_raw(Box::new(LoCore { inner: Mutex::new(Engine::new(bytes)) }))
    });
    r.unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "C" fn lo_core_free(core: *mut LoCore) {
    if !core.is_null() {
        unsafe { drop(Box::from_raw(core)) };
    }
}

#[no_mangle]
pub extern "C" fn lo_string_free(s: *mut c_char) {
    if !s.is_null() {
        unsafe { drop(CString::from_raw(s)) };
    }
}

#[no_mangle]
pub extern "C" fn lo_set_observer(core: *mut LoCore, lat_deg: f64, lon_deg: f64, alt_m: f64) {
    let p = with_core(core, |e| {
        e.set_observer(lat_deg, lon_deg, alt_m);
        String::new()
    });
    lo_string_free(p);
}

#[no_mangle]
pub extern "C" fn lo_load_gp_json(core: *mut LoCore, json: *const c_char) -> i32 {
    let s = unsafe { cstr(json) }.to_string();
    let mut out = -1i32;
    let p = with_core(core, |e| {
        out = match e.load_gp_json(&s) {
            Ok(n) => n as i32,
            Err(_) => -1,
        };
        String::new()
    });
    lo_string_free(p);
    out
}

#[no_mangle]
pub extern "C" fn lo_satellites_json(core: *mut LoCore) -> *mut c_char {
    with_core(core, |e| e.satellites_json())
}

#[no_mangle]
pub extern "C" fn lo_passes_json(core: *mut LoCore, unix_start: f64, hours: f64, min_el_deg: f64, norad: i32) -> *mut c_char {
    with_core(core, |e| e.passes_json(unix_start, hours, min_el_deg, norad))
}

#[no_mangle]
pub extern "C" fn lo_set_target(core: *mut LoCore, norad: i32) -> i32 {
    let mut out = -1;
    let p = with_core(core, |e| {
        out = if e.set_target(norad) { 0 } else { -1 };
        String::new()
    });
    lo_string_free(p);
    out
}

#[no_mangle]
pub extern "C" fn lo_reset_tracking(core: *mut LoCore) {
    let p = with_core(core, |e| {
        e.reset_tracking();
        String::new()
    });
    lo_string_free(p);
}

#[no_mangle]
pub extern "C" fn lo_configure(core: *mut LoCore, json: *const c_char) -> *mut c_char {
    let s = unsafe { cstr(json) }.to_string();
    with_core(core, |e| e.configure(&s))
}

#[no_mangle]
pub extern "C" fn lo_guide_json(
    core: *mut LoCore,
    unix_time: f64,
    r_enu_dev: *const f64,
    width: u32,
    height: u32,
    fx: f64,
    fy: f64,
    cx: f64,
    cy: f64,
) -> *mut c_char {
    if r_enu_dev.is_null() {
        return err_json("null r_enu_dev");
    }
    let r: [f64; 9] = unsafe { std::slice::from_raw_parts(r_enu_dev, 9) }.try_into().unwrap();
    with_core(core, |e| e.guide_json(unix_time, &r, width, height, fx, fy, cx, cy))
}

#[no_mangle]
pub extern "C" fn lo_process_frame_json(core: *mut LoCore, frame: *const LoFrame, luma: *const u8) -> *mut c_char {
    if frame.is_null() || luma.is_null() {
        return err_json("null frame");
    }
    let f = unsafe { &*frame };
    if f.width == 0 || f.height == 0 || (f.stride as usize) < f.width as usize {
        return err_json("bad frame geometry");
    }
    let len = f.stride as usize * f.height as usize;
    let data = unsafe { std::slice::from_raw_parts(luma, len) };
    let fin = FrameIn {
        unix_time: f.unix_time,
        exposure_s: f.exposure_s,
        width: f.width as usize,
        height: f.height as usize,
        stride: f.stride as usize,
        fx: f.fx,
        fy: f.fy,
        cx: f.cx,
        cy: f.cy,
        r_enu_dev: f.r_enu_dev,
        row_time_s: f.row_time_s,
    };
    with_core(core, |e| e.process_frame_json(&fin, data))
}

#[no_mangle]
pub extern "C" fn lo_load_gp_json_group(core: *mut LoCore, json: *const c_char, group: *const c_char) -> i32 {
    let s = unsafe { cstr(json) }.to_string();
    let g = unsafe { cstr(group) }.to_string();
    let mut out = -1i32;
    let p = with_core(core, |e| {
        out = match e.load_gp_json_group(&s, if g.is_empty() { None } else { Some(&g) }) {
            Ok(n) => n as i32,
            Err(_) => -1,
        };
        String::new()
    });
    lo_string_free(p);
    out
}

#[no_mangle]
pub extern "C" fn lo_groups_json(core: *mut LoCore) -> *mut c_char {
    with_core(core, |e| e.groups_json())
}

#[no_mangle]
pub extern "C" fn lo_passes_filtered_json(core: *mut LoCore, unix_start: f64, hours: f64, min_el_deg: f64, filter_json: *const c_char) -> *mut c_char {
    let f = unsafe { cstr(filter_json) }.to_string();
    with_core(core, |e| e.passes_filtered_json(unix_start, hours, min_el_deg, if f.is_empty() { "{}" } else { &f }))
}
