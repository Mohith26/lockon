//! Engine stub (replaced by the real implementation).
pub struct FrameIn {
    pub unix_time: f64, pub exposure_s: f64, pub width: usize, pub height: usize, pub stride: usize,
    pub fx: f64, pub fy: f64, pub cx: f64, pub cy: f64, pub r_enu_dev: [f64; 9], pub row_time_s: f64,
}
pub struct Engine;
impl Engine {
    pub fn new(_c: &[u8]) -> Self { Engine }
    pub fn set_observer(&mut self, _a: f64, _b: f64, _c: f64) {}
    pub fn load_gp_json(&mut self, _s: &str) -> Result<usize, String> { Ok(0) }
    pub fn satellites_json(&self) -> String { "[]".into() }
    pub fn passes_json(&mut self, _a: f64, _b: f64, _c: f64, _n: i32) -> String { "{\"passes\":[]}".into() }
    pub fn set_target(&mut self, _n: i32) -> bool { true }
    pub fn reset_tracking(&mut self) {}
    pub fn configure(&mut self, _s: &str) -> String { "{}".into() }
    #[allow(clippy::too_many_arguments)]
    pub fn guide_json(&mut self, t: f64, _r: &[f64; 9], _w: u32, _h: u32, _fx: f64, _fy: f64, _cx: f64, _cy: f64) -> String {
        format!("{{\"t\":{t},\"attitude_source\":\"compass\",\"state\":\"NO_TARGET\",\"target\":null,\"labels\":[]}}")
    }
    pub fn process_frame_json(&mut self, f: &FrameIn, _d: &[u8]) -> String {
        format!("{{\"t\":{},\"n_blobs\":0,\"blobs\":[],\"state\":\"NO_TARGET\",\"target\":null}}", f.unix_time)
    }
}
