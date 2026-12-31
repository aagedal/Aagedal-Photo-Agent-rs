use crate::analysis::ui_or_english;
use crate::decoder::bgra8_to_render_image;
use crate::metadata::LocationInfo;
use crate::templates::app_config_dir;
use anyhow::{Context, Result, anyhow};
use gpui::RenderImage;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f64::consts::PI;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const USER_AGENT: &str = "AagedalPhotoAgent/0.2 (+https://github.com/Aagedal-Photo-Agent)";
pub const TILE_SIZE: f64 = 256.0;
pub const MIN_MAP_ZOOM: u8 = 2;
pub const MAX_MAP_ZOOM: u8 = 18;
pub const DEFAULT_MAP_LAT: f64 = 59.9139; // Oslo fallback when no GPS set
pub const DEFAULT_MAP_LON: f64 = 10.7522;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum MapTileStyle {
    #[default]
    Dark,
    Street,
    Satellite,
}

impl MapTileStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => crate::tr!("Dark"),
            Self::Street => crate::tr!("Street"),
            Self::Satellite => crate::tr!("Satellite"),
        }
    }

    pub fn cache_key(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Street => "street",
            Self::Satellite => "satellite",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Dark => Self::Street,
            Self::Street => Self::Satellite,
            Self::Satellite => Self::Dark,
        }
    }

    pub fn tile_url(self, z: u8, x: u32, y: u32) -> String {
        match self {
            // CARTO's keyless basemaps now return "API key required" tiles, so the dark map is
            // OpenStreetMap's standard tiles (as SwiftUI uses) darkened on decode.
            Self::Dark | Self::Street => format!("https://tile.openstreetmap.org/{z}/{x}/{y}.png"),
            Self::Satellite => format!(
                "https://server.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/{z}/{y}/{x}"
            ),
        }
    }

    pub fn attribution(self) -> &'static str {
        match self {
            Self::Dark | Self::Street => crate::tr!("Map tiles & geocoding © OpenStreetMap contributors"),
            Self::Satellite => crate::tr!("Imagery © Esri · Reverse geocoding © OpenStreetMap contributors"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReverseGeocodeResult {
    pub lat: f64,
    pub lon: f64,
    pub display_name: String,
    pub sublocation: String,
    pub city: String,
    pub state: String,
    pub country: String,
    /// ISO-3166-1 alpha-3 code when known (IPTC standard), else alpha-2 uppercase.
    pub country_code: String,
    /// ISO-3166-1 alpha-2 uppercase code returned by Nominatim.
    pub country_code_alpha2: String,
    pub road: String,
    pub postcode: String,
}

impl Default for ReverseGeocodeResult {
    fn default() -> Self {
        Self {
            lat: 0.0,
            lon: 0.0,
            display_name: String::new(),
            sublocation: String::new(),
            city: String::new(),
            state: String::new(),
            country: String::new(),
            country_code: String::new(),
            country_code_alpha2: String::new(),
            road: String::new(),
            postcode: String::new(),
        }
    }
}

impl ReverseGeocodeResult {
    pub fn short_label(&self) -> String {
        let mut parts = Vec::new();
        if !self.sublocation.trim().is_empty() {
            parts.push(self.sublocation.trim());
        }
        if !self.city.trim().is_empty()
            && !parts
                .iter()
                .any(|p| p.eq_ignore_ascii_case(self.city.trim()))
        {
            parts.push(self.city.trim());
        }
        if !self.country.trim().is_empty()
            && !parts
                .iter()
                .any(|p| p.eq_ignore_ascii_case(self.country.trim()))
        {
            parts.push(self.country.trim());
        }
        if parts.is_empty() {
            if !self.display_name.trim().is_empty() {
                self.display_name.trim().to_string()
            } else {
                format!("{:.5}, {:.5}", self.lat, self.lon)
            }
        } else {
            parts.join(", ")
        }
    }

    #[allow(dead_code)]
    pub fn to_location_info(&self) -> LocationInfo {
        LocationInfo {
            sublocation: self.sublocation.clone(),
            city: self.city.clone(),
            state: self.state.clone(),
            country: self.country.clone(),
            country_code: self.country_code.clone(),
        }
    }

    pub fn apply_to_location(&self, loc: &mut LocationInfo, overwrite: bool) {
        if overwrite || loc.sublocation.trim().is_empty() {
            if !self.sublocation.trim().is_empty() {
                loc.sublocation = self.sublocation.clone();
            }
        }
        if overwrite || loc.city.trim().is_empty() {
            if !self.city.trim().is_empty() {
                loc.city = self.city.clone();
            }
        }
        if overwrite || loc.state.trim().is_empty() {
            if !self.state.trim().is_empty() {
                loc.state = self.state.clone();
            }
        }
        if overwrite || loc.country.trim().is_empty() {
            if !self.country.trim().is_empty() {
                loc.country = self.country.clone();
            }
        }
        if overwrite || loc.country_code.trim().is_empty() {
            if !self.country_code.trim().is_empty() {
                loc.country_code = self.country_code.clone();
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocationVerificationStatus {
    Match,
    Mismatch,
    Unfilled,
}

#[derive(Debug, Clone)]
pub struct LocationVerification {
    pub status: LocationVerificationStatus,
    pub summary: String,
    pub detail: String,
}

/// Cross-check reverse-geocoded GPS coordinates against IPTC `LocationCreated` / `LocationShown`.
pub fn verify_iptc_against_geocode(
    loc_created: &LocationInfo,
    loc_shown: &LocationInfo,
    geo: &ReverseGeocodeResult,
    localize: bool,
) -> LocationVerification {
    let iptc = if !loc_created.is_empty() {
        loc_created
    } else if !loc_shown.is_empty() {
        loc_shown
    } else {
        return LocationVerification {
            status: LocationVerificationStatus::Unfilled,
            summary: geo.short_label(),
            detail: ui_or_english!(
                localize,
                tr!(
                    "Reverse geocoded to %@ — IPTC location fields are empty. Click apply to populate.",
                    geo.display_name
                )
            ),
        };
    };

    let norm = |s: &str| s.trim().to_ascii_lowercase();
    let mut checks = 0usize;
    let mut matches = 0usize;
    let mut mismatches = Vec::new();

    if !iptc.country_code.trim().is_empty() && !geo.country_code.trim().is_empty() {
        checks += 1;
        let ic = norm(&iptc.country_code);
        if ic == norm(&geo.country_code) || ic == norm(&geo.country_code_alpha2) {
            matches += 1;
        } else {
            mismatches.push(ui_or_english!(
                localize,
                tr!(
                    "Code IPTC=%1$@ vs GPS=%2$@",
                    iptc.country_code.trim(),
                    geo.country_code.trim()
                )
            ));
        }
    } else if !iptc.country.trim().is_empty() && !geo.country.trim().is_empty() {
        checks += 1;
        let ic = norm(&iptc.country);
        let gc = norm(&geo.country);
        if ic == gc || ic.contains(&gc) || gc.contains(&ic) {
            matches += 1;
        } else {
            mismatches.push(ui_or_english!(
                localize,
                tr!("Country IPTC=%1$@ vs GPS=%2$@", iptc.country.trim(), geo.country.trim())
            ));
        }
    }

    if !iptc.city.trim().is_empty() && !geo.city.trim().is_empty() {
        checks += 1;
        let ic = norm(&iptc.city);
        let gc = norm(&geo.city);
        if ic == gc || ic.contains(&gc) || gc.contains(&ic) {
            matches += 1;
        } else {
            mismatches.push(ui_or_english!(
                localize,
                tr!("City IPTC=%1$@ vs GPS=%2$@", iptc.city.trim(), geo.city.trim())
            ));
        }
    }

    if !mismatches.is_empty() {
        LocationVerification {
            status: LocationVerificationStatus::Mismatch,
            summary: ui_or_english!(localize, tr!("Mismatch · %@", geo.short_label())),
            detail: ui_or_english!(
                localize,
                tr!(
                    "GPS resolves to %1$@ (%2$@) — differs from IPTC (%3$@)",
                    geo.short_label(),
                    geo.display_name,
                    mismatches.join("; ")
                )
            ),
        }
    } else if checks > 0 && matches == checks {
        LocationVerification {
            status: LocationVerificationStatus::Match,
            summary: ui_or_english!(localize, tr!("Verified · %@", geo.short_label())),
            detail: ui_or_english!(
                localize,
                tr!("GPS matches IPTC location: %@", geo.display_name)
            ),
        }
    } else {
        LocationVerification {
            status: LocationVerificationStatus::Unfilled,
            summary: geo.short_label(),
            detail: ui_or_english!(localize, tr!("GPS resolves to %@", geo.display_name)),
        }
    }
}

/// Quantize `(lat, lon)` to ~11m (4 decimal places) for caching reverse-geocode lookups.
pub fn geocode_cache_key(lat: f64, lon: f64) -> String {
    format!("{:.4},{:.4}", lat, lon)
}

pub fn clamp_lat(lat: f64) -> f64 {
    lat.clamp(-85.05112878, 85.05112878)
}

pub fn wrap_lon(lon: f64) -> f64 {
    let mut l = lon;
    while l < -180.0 {
        l += 360.0;
    }
    while l > 180.0 {
        l -= 360.0;
    }
    l
}

/// Web Mercator (EPSG:3857) projection to world pixel coordinates at `zoom`.
pub fn lat_lon_to_world_px(lat: f64, lon: f64, zoom: u8) -> (f64, f64) {
    let lat = clamp_lat(lat);
    let lon = wrap_lon(lon);
    let scale = TILE_SIZE * (1u64 << zoom) as f64;
    let x = (lon + 180.0) / 360.0 * scale;
    let lat_rad = lat.to_radians();
    let y = (1.0 - (lat_rad.tan() + 1.0 / lat_rad.cos()).ln() / PI) * 0.5 * scale;
    (x, y)
}

/// Inverse Web Mercator projection from world pixel coordinates back to `(lat, lon)`.
pub fn world_px_to_lat_lon(wx: f64, wy: f64, zoom: u8) -> (f64, f64) {
    let scale = TILE_SIZE * (1u64 << zoom) as f64;
    let lon = wrap_lon(wx / scale * 360.0 - 180.0);
    let n = PI - 2.0 * PI * (wy / scale).clamp(0.0, 1.0);
    let lat = clamp_lat(n.sinh().atan().to_degrees());
    (lat, lon)
}

/// Convert a viewport-local pixel `(px_x, px_y)` to `(lat, lon)`.
pub fn viewport_px_to_lat_lon(
    center_lat: f64,
    center_lon: f64,
    zoom: u8,
    viewport_w: f64,
    viewport_h: f64,
    px_x: f64,
    px_y: f64,
) -> (f64, f64) {
    let (cx, cy) = lat_lon_to_world_px(center_lat, center_lon, zoom);
    let wx = cx + (px_x - viewport_w * 0.5);
    let wy = cy + (px_y - viewport_h * 0.5);
    world_px_to_lat_lon(wx, wy, zoom)
}

/// Project `(lat, lon)` into viewport-local pixel coordinates `(x, y)`.
pub fn lat_lon_to_viewport_px(
    center_lat: f64,
    center_lon: f64,
    zoom: u8,
    viewport_w: f64,
    viewport_h: f64,
    lat: f64,
    lon: f64,
) -> (f64, f64) {
    let (cx, cy) = lat_lon_to_world_px(center_lat, center_lon, zoom);
    let (px, py) = lat_lon_to_world_px(lat, lon, zoom);
    let scale = TILE_SIZE * (1u64 << zoom) as f64;
    let mut dx = px - cx;
    if dx > scale * 0.5 {
        dx -= scale;
    } else if dx < -scale * 0.5 {
        dx += scale;
    }
    (viewport_w * 0.5 + dx, viewport_h * 0.5 + (py - cy))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VisibleTile {
    pub z: u8,
    pub x: u32,
    pub y: u32,
    pub left_px: f32,
    pub top_px: f32,
}

/// Compute all slippy tiles intersecting a viewport centered at `(center_lat, center_lon)`.
pub fn visible_tiles(
    center_lat: f64,
    center_lon: f64,
    zoom: u8,
    viewport_w: f64,
    viewport_h: f64,
) -> Vec<VisibleTile> {
    let w = viewport_w.max(64.0);
    let h = viewport_h.max(64.0);
    let (cx, cy) = lat_lon_to_world_px(center_lat, center_lon, zoom);
    let left_w = cx - w * 0.5;
    let top_w = cy - h * 0.5;
    let right_w = cx + w * 0.5;
    let bottom_w = cy + h * 0.5;

    let max_tile = (1i64 << zoom) as i64;
    let min_tx = (left_w / TILE_SIZE).floor() as i64;
    let max_tx = (right_w / TILE_SIZE).floor() as i64;
    let min_ty = ((top_w / TILE_SIZE).floor() as i64).clamp(0, max_tile - 1);
    let max_ty = ((bottom_w / TILE_SIZE).floor() as i64).clamp(0, max_tile - 1);

    let mut tiles = Vec::new();
    for ty in min_ty..=max_ty {
        for tx in min_tx..=max_tx {
            let wrapped_x = tx.rem_euclid(max_tile) as u32;
            let left_px = (tx as f64 * TILE_SIZE - left_w) as f32;
            let top_px = (ty as f64 * TILE_SIZE - top_w) as f32;
            tiles.push(VisibleTile {
                z: zoom,
                x: wrapped_x,
                y: ty as u32,
                left_px,
                top_px,
            });
        }
    }
    tiles
}

/// Format decimal coordinates into degrees-minutes-seconds for OSINT / tooltips.
pub fn format_dms(lat: f64, lon: f64) -> String {
    fn one(val: f64, pos: char, neg: char) -> String {
        let hemi = if val < 0.0 { neg } else { pos };
        let abs = val.abs();
        let d = abs.floor() as u32;
        let m_full = (abs - d as f64) * 60.0;
        let m = m_full.floor() as u32;
        let s = (m_full - m as f64) * 60.0;
        format!("{d}°{m:02}'{s:04.1}\"{hemi}")
    }
    format!("{} {}", one(lat, 'N', 'S'), one(lon, 'E', 'W'))
}

/// Parse `"59.9139, 10.7522"` or `"59.9139 10.7522"` into `(lat, lon)`.
pub fn parse_lat_lon_pair(raw: &str) -> Option<(f64, f64)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parts: Vec<&str> = if trimmed.contains(',') {
        trimmed.split(',').collect()
    } else {
        trimmed.split_whitespace().collect()
    };
    if parts.len() != 2 {
        return None;
    }
    let lat: f64 = parts[0].trim().parse().ok()?;
    let lon: f64 = parts[1].trim().parse().ok()?;
    if lat.is_finite() && lon.is_finite() && (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) {
        Some((lat, lon))
    } else {
        None
    }
}

pub fn osm_external_url(lat: f64, lon: f64, zoom: u8) -> String {
    let z = zoom.clamp(MIN_MAP_ZOOM, MAX_MAP_ZOOM);
    format!("https://www.openstreetmap.org/?mlat={lat:.6}&mlon={lon:.6}#map={z}/{lat:.6}/{lon:.6}")
}

/// The on-disk cache folder for a style's *source* tiles: Dark and Street share the OSM tiles.
fn tile_source_key(style: MapTileStyle) -> &'static str {
    match style {
        MapTileStyle::Dark | MapTileStyle::Street => MapTileStyle::Street.cache_key(),
        MapTileStyle::Satellite => MapTileStyle::Satellite.cache_key(),
    }
}

/// Deletes the cache of CARTO tiles once per launch: since CARTO started requiring an API key,
/// it holds "API key required" placeholder images.
fn remove_retired_carto_cache() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        let _ = std::fs::remove_dir_all(app_config_dir().join("map_tile_cache").join("dark"));
    });
}

fn tile_cache_path(style: MapTileStyle, z: u8, x: u32, y: u32) -> PathBuf {
    app_config_dir()
        .join("map_tile_cache")
        .join(tile_source_key(style))
        .join(z.to_string())
        .join(x.to_string())
        .join(format!("{y}.img"))
}

/// Turns a light map pixel dark while keeping its hue (water stays blue, parks green): luma
/// is inverted into a compressed dark range and chroma is muted, as in YIQ space.
fn darken_map_pixel(r: u8, g: u8, b: u8) -> [u8; 3] {
    let (r, g, b) = (f32::from(r), f32::from(g), f32::from(b));
    let y = 0.299 * r + 0.587 * g + 0.114 * b;
    let i = 0.596 * r - 0.274 * g - 0.322 * b;
    let q = 0.211 * r - 0.523 * g + 0.312 * b;
    let y = 28.0 + (255.0 - y) * 0.72;
    let (i, q) = (i * 0.55, q * 0.55);
    let to_u8 = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    [
        to_u8(y + 0.956 * i + 0.621 * q),
        to_u8(y - 0.272 * i - 0.647 * q),
        to_u8(y - 1.106 * i + 1.703 * q),
    ]
}

fn decode_tile_bytes(style: MapTileStyle, bytes: &[u8]) -> Result<Arc<RenderImage>> {
    let img = image::load_from_memory(bytes)
        .context("decode map tile image")?
        .to_rgba8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Err(anyhow!("empty map tile"));
    }
    let mut bgra = img.into_raw();
    let dark = style == MapTileStyle::Dark;
    for px in bgra.chunks_exact_mut(4) {
        if dark {
            let [r, g, b] = darken_map_pixel(px[0], px[1], px[2]);
            px[0] = r;
            px[1] = g;
            px[2] = b;
        }
        px.swap(0, 2);
    }
    bgra8_to_render_image(w, h, bgra)
        .map(Arc::new)
        .ok_or_else(|| anyhow!("failed to build render image for map tile"))
}

/// Fetch a slippy map tile (disk-cached, then HTTPS via `curl`) and decode to GPUI `RenderImage`.
pub fn fetch_map_tile(style: MapTileStyle, z: u8, x: u32, y: u32) -> Result<Arc<RenderImage>> {
    remove_retired_carto_cache();
    let cache_path = tile_cache_path(style, z, x, y);
    if let Ok(bytes) = std::fs::read(&cache_path)
        && let Ok(decoded) = decode_tile_bytes(style, &bytes)
    {
        return Ok(decoded);
    }

    let url = style.tile_url(z, x, y);
    let output = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "8",
            "-A",
            USER_AGENT,
            &url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .context("invoke curl for map tile")?;

    if !output.status.success() || output.stdout.is_empty() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!("tile fetch failed ({}): {}", output.status, err.trim()));
    }

    let decoded = decode_tile_bytes(style, &output.stdout)?;
    if let Some(parent) = cache_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&cache_path, &output.stdout);
    Ok(decoded)
}

fn geocode_cache_path() -> PathBuf {
    app_config_dir().join("reverse_geocode_cache.json")
}

pub fn load_geocode_cache() -> HashMap<String, ReverseGeocodeResult> {
    std::fs::read(geocode_cache_path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save_geocode_cache(cache: &HashMap<String, ReverseGeocodeResult>) {
    let path = geocode_cache_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(cache) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

fn rate_limit_nominatim() {
    static LAST_REQ: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    let lock = LAST_REQ.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = lock.lock() {
        if let Some(prev) = *guard {
            let min_gap = Duration::from_millis(1050);
            let elapsed = prev.elapsed();
            if elapsed < min_gap {
                std::thread::sleep(min_gap - elapsed);
            }
        }
        *guard = Some(Instant::now());
    }
}

/// Reverse-geocode `(lat, lon)` via OpenStreetMap Nominatim (`format=jsonv2`).
pub fn reverse_geocode(lat: f64, lon: f64) -> Result<ReverseGeocodeResult> {
    rate_limit_nominatim();
    let url = format!(
        "https://nominatim.openstreetmap.org/reverse?format=jsonv2&lat={lat:.6}&lon={lon:.6}&zoom=18&addressdetails=1&accept-language=en"
    );
    let output = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "10",
            "-A",
            USER_AGENT,
            &url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .context("invoke curl for reverse geocode")?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!("Nominatim reverse geocode failed: {}", err.trim()));
    }

    parse_nominatim_json(&output.stdout, Some((lat, lon)))
}

/// Forward-geocode a place/venue/city string via Nominatim (`format=jsonv2&limit=1`).
pub fn forward_geocode(query: &str) -> Result<Option<ReverseGeocodeResult>> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(None);
    }
    if let Some((lat, lon)) = parse_lat_lon_pair(q) {
        return Ok(Some(reverse_geocode(lat, lon).unwrap_or(ReverseGeocodeResult {
            lat,
            lon,
            display_name: format!("{lat:.5}, {lon:.5}"),
            ..Default::default()
        })));
    }
    rate_limit_nominatim();
    let encoded = percent_encode_query(q);
    let url = format!(
        "https://nominatim.openstreetmap.org/search?format=jsonv2&q={encoded}&limit=1&addressdetails=1&accept-language=en"
    );
    let output = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "10",
            "-A",
            USER_AGENT,
            &url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .context("invoke curl for forward geocode")?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!("Nominatim search failed: {}", err.trim()));
    }

    let arr: serde_json::Value =
        serde_json::from_slice(&output.stdout).context("parse Nominatim search JSON")?;
    let Some(first) = arr.as_array().and_then(|a| a.first()) else {
        return Ok(None);
    };
    let bytes = serde_json::to_vec(first)?;
    Ok(Some(parse_nominatim_json(&bytes, None)?))
}

fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn parse_nominatim_json(
    bytes: &[u8],
    fallback_coords: Option<(f64, f64)>,
) -> Result<ReverseGeocodeResult> {
    let v: serde_json::Value =
        serde_json::from_slice(bytes).context("parse Nominatim JSON")?;
    if let Some(err) = v.get("error").and_then(|e| e.as_str()) {
        return Err(anyhow!("Nominatim: {err}"));
    }

    let lat = v
        .get("lat")
        .and_then(|x| x.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| x.as_f64()))
        .or_else(|| fallback_coords.map(|c| c.0))
        .ok_or_else(|| anyhow!("missing lat in Nominatim response"))?;
    let lon = v
        .get("lon")
        .and_then(|x| x.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| x.as_f64()))
        .or_else(|| fallback_coords.map(|c| c.1))
        .ok_or_else(|| anyhow!("missing lon in Nominatim response"))?;

    let display_name = v
        .get("display_name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let top_name = v.get("name").and_then(|x| x.as_str()).unwrap_or("").trim();

    let addr = v.get("address");
    let first_of = |keys: &[&str]| -> String {
        if let Some(a) = addr {
            for k in keys {
                if let Some(s) = a.get(*k).and_then(|x| x.as_str())
                    && !s.trim().is_empty()
                {
                    return s.trim().to_string();
                }
            }
        }
        String::new()
    };

    let mut sublocation = first_of(&[
        "stadium",
        "amenity",
        "tourism",
        "leisure",
        "building",
        "attraction",
        "historic",
        "neighbourhood",
        "quarter",
        "suburb",
        "city_district",
        "road",
    ]);
    if sublocation.is_empty() && !top_name.is_empty() {
        sublocation = top_name.to_string();
    }

    let city = first_of(&[
        "city",
        "town",
        "village",
        "municipality",
        "hamlet",
        "borough",
        "county",
    ]);
    let state = first_of(&["state", "province", "region", "state_district", "county"]);
    let country = first_of(&["country"]);
    let road = first_of(&["road", "pedestrian", "footway"]);
    let postcode = first_of(&["postcode"]);
    let alpha2 = first_of(&["country_code"]).to_ascii_uppercase();
    let country_code = alpha2_to_alpha3(&alpha2)
        .map(str::to_string)
        .unwrap_or_else(|| alpha2.clone());

    Ok(ReverseGeocodeResult {
        lat,
        lon,
        display_name,
        sublocation,
        city,
        state,
        country,
        country_code,
        country_code_alpha2: alpha2,
        road,
        postcode,
    })
}

/// Map common ISO-3166-1 alpha-2 country codes to IPTC-standard ISO alpha-3 codes.
pub fn alpha2_to_alpha3(a2: &str) -> Option<&'static str> {
    match a2.trim().to_ascii_uppercase().as_str() {
        "NO" => Some("NOR"),
        "SE" => Some("SWE"),
        "DK" => Some("DNK"),
        "FI" => Some("FIN"),
        "IS" => Some("ISL"),
        "GB" | "UK" => Some("GBR"),
        "IE" => Some("IRL"),
        "US" => Some("USA"),
        "CA" => Some("CAN"),
        "DE" => Some("DEU"),
        "FR" => Some("FRA"),
        "ES" => Some("ESP"),
        "PT" => Some("PRT"),
        "IT" => Some("ITA"),
        "NL" => Some("NLD"),
        "BE" => Some("BEL"),
        "CH" => Some("CHE"),
        "AT" => Some("AUT"),
        "PL" => Some("POL"),
        "CZ" => Some("CZE"),
        "SK" => Some("SVK"),
        "HU" => Some("HUN"),
        "RO" => Some("ROU"),
        "BG" => Some("BGR"),
        "GR" => Some("GRC"),
        "TR" => Some("TUR"),
        "UA" => Some("UKR"),
        "RU" => Some("RUS"),
        "EE" => Some("EST"),
        "LV" => Some("LVA"),
        "LT" => Some("LTU"),
        "HR" => Some("HRV"),
        "SI" => Some("SVN"),
        "RS" => Some("SRB"),
        "JP" => Some("JPN"),
        "KR" => Some("KOR"),
        "CN" => Some("CHN"),
        "TW" => Some("TWN"),
        "IN" => Some("IND"),
        "AU" => Some("AUS"),
        "NZ" => Some("NZL"),
        "BR" => Some("BRA"),
        "AR" => Some("ARG"),
        "MX" => Some("MEX"),
        "ZA" => Some("ZAF"),
        "EG" => Some("EGY"),
        "IL" => Some("ISR"),
        "AE" => Some("ARE"),
        "SA" => Some("SAU"),
        "SG" => Some("SGP"),
        "TH" => Some("THA"),
        "VN" => Some("VNM"),
        "ID" => Some("IDN"),
        "PH" => Some("PHL"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_tiles_come_from_osm_and_darken_keeping_hue() {
        // CARTO now requires an API key; Dark shares Street's OSM source and cache.
        assert_eq!(MapTileStyle::Dark.tile_url(3, 1, 2), MapTileStyle::Street.tile_url(3, 1, 2));
        assert_eq!(tile_source_key(MapTileStyle::Dark), tile_source_key(MapTileStyle::Street));
        let luma = |[r, g, b]: [u8; 3]| 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
        // OSM land and white become dark; black label text becomes light.
        assert!(luma(darken_map_pixel(242, 239, 233)) < 45.0);
        assert!(luma(darken_map_pixel(0, 0, 0)) > 190.0);
        // OSM water stays blue-ish, parks green-ish.
        let [r, _, b] = darken_map_pixel(170, 211, 223);
        assert!(b > r, "water should stay blue");
        let [r, g, b] = darken_map_pixel(200, 250, 204);
        assert!(g > r && g > b, "parks should stay green");
    }

    #[test]
    fn web_mercator_roundtrip_is_accurate() {
        for &(lat, lon) in &[(59.9139, 10.7522), (35.6762, 139.6503), (-33.8688, 151.2093), (40.7128, -74.0060)] {
            for zoom in [4u8, 10, 14, 17] {
                let (wx, wy) = lat_lon_to_world_px(lat, lon, zoom);
                let (rlat, rlon) = world_px_to_lat_lon(wx, wy, zoom);
                assert!((rlat - lat).abs() < 1e-5, "lat mismatch at z={zoom}: {rlat} vs {lat}");
                assert!((rlon - lon).abs() < 1e-5, "lon mismatch at z={zoom}: {rlon} vs {lon}");
            }
        }
    }

    #[test]
    fn viewport_projection_roundtrip_and_visible_tiles() {
        let (px_x, px_y) = lat_lon_to_viewport_px(59.9139, 10.7522, 14, 300.0, 200.0, 59.9139, 10.7522);
        assert!((px_x - 150.0).abs() < 1e-4);
        assert!((px_y - 100.0).abs() < 1e-4);

        let (lat, lon) = viewport_px_to_lat_lon(59.9139, 10.7522, 14, 300.0, 200.0, 200.0, 50.0);
        let (rx, ry) = lat_lon_to_viewport_px(59.9139, 10.7522, 14, 300.0, 200.0, lat, lon);
        assert!((rx - 200.0).abs() < 1e-3);
        assert!((ry - 50.0).abs() < 1e-3);

        let tiles = visible_tiles(59.9139, 10.7522, 14, 300.0, 200.0);
        assert!(!tiles.is_empty());
        assert!(tiles.len() <= 9);
    }

    #[test]
    fn nominatim_parse_and_osint_verification() {
        let sample = br#"{
            "lat": "59.9138688",
            "lon": "10.7522454",
            "name": "Stortinget",
            "display_name": "Stortinget, Karl Johans gate, Sentrum, Oslo, 0026, Norway",
            "address": {
                "building": "Stortinget",
                "road": "Karl Johans gate",
                "suburb": "Sentrum",
                "city": "Oslo",
                "state": "Oslo",
                "postcode": "0026",
                "country": "Norway",
                "country_code": "no"
            }
        }"#;
        let res = parse_nominatim_json(sample, None).unwrap();
        assert_eq!(res.sublocation, "Stortinget");
        assert_eq!(res.city, "Oslo");
        assert_eq!(res.country, "Norway");
        assert_eq!(res.country_code, "NOR");
        assert_eq!(res.country_code_alpha2, "NO");

        // Unfilled IPTC
        let empty = LocationInfo::default();
        let v_empty = verify_iptc_against_geocode(&empty, &empty, &res, false);
        assert_eq!(v_empty.status, LocationVerificationStatus::Unfilled);

        // Matching IPTC
        let matching = LocationInfo {
            city: "Oslo".into(),
            country: "Norway".into(),
            country_code: "NOR".into(),
            ..Default::default()
        };
        let v_ok = verify_iptc_against_geocode(&matching, &empty, &res, false);
        assert_eq!(v_ok.status, LocationVerificationStatus::Match);

        // Mismatched IPTC
        let wrong = LocationInfo {
            city: "Stockholm".into(),
            country: "Sweden".into(),
            country_code: "SWE".into(),
            ..Default::default()
        };
        let v_bad = verify_iptc_against_geocode(&wrong, &empty, &res, false);
        assert_eq!(v_bad.status, LocationVerificationStatus::Mismatch);
    }

    #[test]
    fn parse_coords_and_dms_formatting() {
        assert_eq!(parse_lat_lon_pair("59.9139, 10.7522"), Some((59.9139, 10.7522)));
        assert_eq!(parse_lat_lon_pair("-33.8688 151.2093"), Some((-33.8688, 151.2093)));
        assert_eq!(parse_lat_lon_pair("95.0, 10.0"), None);
        let dms = format_dms(59.9139, 10.7522);
        assert!(dms.contains("59°") && dms.contains('N') && dms.contains('E'));
    }
}

