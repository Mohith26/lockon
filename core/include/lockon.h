// lockon.h - C ABI for lockon-core (Rust). ABI v1 (frozen).
// All functions are thread-safe (the core holds an internal mutex).
// Every returned char* is a UTF-8 JSON string owned by Rust: free it with lo_string_free.
#ifndef LOCKON_H
#define LOCKON_H

#include <stdint.h>
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct LoCore LoCore;

// catalog_bytes: contents of catalog.bin (bundled resource).
LoCore *lo_core_new(const uint8_t *catalog_bytes, size_t catalog_len);
void lo_core_free(LoCore *core);
void lo_string_free(char *s);

// Observer location (WGS84). Must be set before passes/guide/frames give meaningful answers.
void lo_set_observer(LoCore *core, double lat_deg, double lon_deg, double alt_m);

// CelesTrak GP data in JSON (OMM) format: a JSON array of objects (FORMAT=json).
// Merges into the loaded set (dedup by NORAD id, newest epoch wins). Returns total satellites loaded, or -1 on parse error.
int32_t lo_load_gp_json(LoCore *core, const char *json);

// [{"norad":25544,"name":"ISS (ZARYA)","epoch":"2026-12-17T12:20:24"}...]
char *lo_satellites_json(LoCore *core);

// Passes for all loaded satellites (or one if norad != 0) in [unix_start, unix_start + hours*3600].
// See docs/API.md for the schema.
char *lo_passes_json(LoCore *core, double unix_start, double hours, double min_el_deg, int32_t norad);

// Select the tracking target. norad == 0 means "sky mode" (star tracking only). Returns 0 ok, -1 unknown id.
int32_t lo_set_target(LoCore *core, int32_t norad);

// Forget attitude calibration / lock state (e.g. after switching lenses).
void lo_reset_tracking(LoCore *core);

// Optional config overrides as JSON object; returns the effective config JSON.
// Pass "{}" to just read it.
char *lo_configure(LoCore *core, const char *json);

// Overlay update without an image, call ~30 Hz from the UI.
// r_enu_dev: row-major 3x3 rotation mapping device-frame vectors to local ENU (East, North, Up).
// width/height/fx/fy/cx/cy: the camera buffer geometry (sensor-native landscape orientation).
char *lo_guide_json(LoCore *core, double unix_time, const double *r_enu_dev,
                    uint32_t width, uint32_t height,
                    double fx, double fy, double cx, double cy);

typedef struct {
    double unix_time;     // UTC seconds since 1970 at the START of exposure of row 0
    double exposure_s;    // exposure duration
    uint32_t width;       // luma plane width (sensor-native landscape orientation, no rotation applied)
    uint32_t height;
    uint32_t stride;      // bytes per row of the luma plane
    double fx, fy, cx, cy;      // intrinsics in buffer pixels
    double r_enu_dev[9];  // device->ENU rotation (row-major) from CoreMotion, sampled at mid-exposure
    double row_time_s;    // rolling-shutter line period in seconds (0 = unknown/ignore)
} LoFrame;

// Process one camera frame. luma points to the Y plane (8-bit). Returns result JSON (docs/API.md).
char *lo_process_frame_json(LoCore *core, const LoFrame *frame, const uint8_t *luma);

// ---- ABI v1.1 (satellite groups) ----

// Like lo_load_gp_json, and tags every object with `group` (may be NULL/""). Objects may also carry a
// "LOCKON_GROUPS" array (bundled gp.json). Group memberships merge across loads. Returns total loaded or -1.
int32_t lo_load_gp_json_group(LoCore *core, const char *json, const char *group);

// [{"group":"starlink","count":6000}, ...] sorted by count.
char *lo_groups_json(LoCore *core);

// Passes for a filtered set, computed in parallel. filter_json e.g.
// {"groups":["visual","stations"],"norads":[25544],"visible_only":true,"max_results":300,"max_mag":null}
// (no groups and no norads = every loaded satellite). Same pass schema as lo_passes_json, plus "groups".
char *lo_passes_filtered_json(LoCore *core, double unix_start, double hours, double min_el_deg, const char *filter_json);

#ifdef __cplusplus
}
#endif

#endif
