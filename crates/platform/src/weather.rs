//! Lightweight Open-Meteo weather fetcher + automatic IP location detection.
//!
//! Uses `crate::web::get` (WinHTTP TLS, zero extra crates or idle threads) and
//! `lumo_core::feeds::weather` so temperature, condition label, and sky icon stay in sync.
use lumo_core::feeds::{self, Sky, Town, Weather};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct CurrentWeather {
    pub town: String,
    pub temp_c: f32,
    pub feels_c: f32,
    pub sky: Sky,
    pub day: bool,
    pub condition: &'static str,
    pub full: Weather,
}

pub const fn condition_label(sky: Sky) -> &'static str {
    match sky {
        Sky::Clear => "Clear",
        Sky::Partly => "Partly cloudy",
        Sky::Cloudy => "Cloudy",
        Sky::Fog => "Fog",
        Sky::Rain => "Rain",
        Sky::Snow => "Snow",
        Sky::Storm => "Storm",
    }
}

/// Build the Open-Meteo forecast URL for `(lat, lon)`.
pub fn forecast_url(lat: f64, lon: f64) -> String {
    format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.3}&longitude={lon:.3}&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code,is_day&hourly=temperature_2m,weather_code,precipitation_probability&daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=7"
    )
}

/// Extract a JSON string value for key `"k"` from a flat JSON object without extra dependencies.
fn json_str(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let mut rest = json.get(json.find(&needle)? + needle.len()..)?;
    rest = rest.trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    if let Ok(cp) = u32::from_str_radix(&hex, 16) {
                        if let Some(ch) = char::from_u32(cp) {
                            out.push(ch);
                        }
                    }
                }
                other => out.push(other),
            },
            other => out.push(other),
        }
    }
    None
}

/// Extract a JSON number (or quoted float string, as `geojs.io` returns) for key `"k"`.
fn json_f64(json: &str, key: &str) -> Option<f64> {
    let needle = format!("\"{key}\"");
    let mut rest = json.get(json.find(&needle)? + needle.len()..)?;
    rest = rest.trim_start().strip_prefix(':')?.trim_start();
    if let Some(quoted) = rest.strip_prefix('"') {
        let end = quoted.find('"')?;
        return quoted[..end].trim().parse::<f64>().ok();
    }
    let len = rest
        .bytes()
        .take_while(|b| b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E'))
        .count();
    rest[..len].parse::<f64>().ok()
}

/// Parse a `Town` from `get.geojs.io/v1/ip/geo.json` or `ipwho.is` JSON payloads.
pub fn parse_ip_geo(json: &str) -> Option<Town> {
    if json.contains("\"success\":false") || json.contains("\"success\": false") {
        return None;
    }
    let lat = json_f64(json, "latitude")?;
    let lon = json_f64(json, "longitude")?;
    if !lat.is_finite() || !lon.is_finite() || lat.abs() > 90.0 || lon.abs() > 180.0 || (lat == 0.0 && lon == 0.0) {
        return None;
    }
    let city = json_str(json, "city").unwrap_or_default().trim().to_string();
    let region_part = json_str(json, "region").unwrap_or_default().trim().to_string();
    let country = json_str(json, "country").unwrap_or_default().trim().to_string();
    let name = if !city.is_empty() {
        city
    } else if !region_part.is_empty() {
        region_part.clone()
    } else if !country.is_empty() {
        country.clone()
    } else {
        "Local".to_string()
    };
    let region = [region_part, country]
        .into_iter()
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case(&name))
        .collect::<Vec<_>>()
        .join(", ");
    Some(Town { name, region, lat, lon })
}

fn geo_cache_path() -> PathBuf {
    crate::util::data_dir().join("weather-geo.txt")
}

fn weather_cache_path() -> PathBuf {
    crate::util::data_dir().join("weather-cache.json")
}

/// Persisted weather snapshot so startup displays live weather in 0 ms even before the network answers.
fn save_cached(town: &Town, cur: &CurrentWeather) {
    let payload = serde_json::json!({
        "ts": crate::util::now(),
        "town": town,
        "full": cur.full,
    });
    let path = weather_cache_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string(&payload) {
        let _ = std::fs::write(path, text);
    }
}

/// Load the cached weather snapshot if it is <= 24 hours old and matches `town` (within 0.15°).
pub fn load_cached(town: Option<&Town>) -> Option<(Town, CurrentWeather)> {
    let raw = std::fs::read_to_string(weather_cache_path()).ok()?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let ts = v.get("ts")?.as_i64()?;
    if crate::util::now().saturating_sub(ts) > 24 * 3600 {
        return None;
    }
    let cached_town: Town = serde_json::from_value(v.get("town")?.clone()).ok()?;
    if let Some(want) = town {
        if (cached_town.lat - want.lat).abs() > 0.15 || (cached_town.lon - want.lon).abs() > 0.15 {
            return None;
        }
    }
    let full: Weather = serde_json::from_value(v.get("full")?.clone()).ok()?;
    let cur = CurrentWeather {
        town: town.map_or_else(|| cached_town.name.clone(), |t| t.name.clone()),
        temp_c: full.temp,
        feels_c: full.feels,
        sky: full.sky,
        day: full.day,
        condition: condition_label(full.sky),
        full,
    };
    Some((town.cloned().unwrap_or(cached_town), cur))
}

/// MET Norway fallback URL (`locationforecast/2.0/compact`, zero API key).
pub fn met_no_url(lat: f64, lon: f64) -> String {
    format!("https://api.met.no/weatherapi/locationforecast/2.0/compact?lat={lat:.4}&lon={lon:.4}")
}

fn fetch_met_no(town: &Town) -> Option<CurrentWeather> {
    let json = crate::web::get(&met_no_url(town.lat, town.lon)).ok()?;
    let full = feeds::weather_met_no(&json)?;
    Some(CurrentWeather {
        town: town.name.clone(),
        temp_c: full.temp,
        feels_c: full.feels,
        sky: full.sky,
        day: full.day,
        condition: condition_label(full.sky),
        full,
    })
}

fn read_cached_town() -> Option<Town> {
    let raw = std::fs::read_to_string(geo_cache_path()).ok()?;
    let mut parts = raw.lines();
    let ts: i64 = parts.next()?.trim().parse().ok()?;
    // Cache auto-detected IP location for 6 hours so startup never blocks or re-queries needlessly.
    if crate::util::now().saturating_sub(ts) > 6 * 3600 {
        return None;
    }
    let name = parts.next()?.trim().to_string();
    let region = parts.next()?.trim().to_string();
    let lat: f64 = parts.next()?.trim().parse().ok()?;
    let lon: f64 = parts.next()?.trim().parse().ok()?;
    if name.is_empty() || !lat.is_finite() || !lon.is_finite() {
        return None;
    }
    Some(Town { name, region, lat, lon })
}

fn write_cached_town(t: &Town) {
    let path = geo_cache_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let clean = |s: &str| s.replace(['\r', '\n'], " ");
    let body = format!("{}\n{}\n{}\n{:.5}\n{:.5}\n", crate::util::now(), clean(&t.name), clean(&t.region), t.lat, t.lon);
    let _ = std::fs::write(path, body);
}

/// Auto-detect the user's current city & coordinates via zero-key HTTPS IP geolocation
/// (`get.geojs.io` with `ipwho.is` fallback), cached locally for 6 hours.
/// Call on a worker thread.
pub fn detect_town() -> Option<Town> {
    if let Some(cached) = read_cached_town() {
        return Some(cached);
    }
    for url in ["https://get.geojs.io/v1/ip/geo.json", "https://ipwho.is/"] {
        if let Ok(json) = crate::web::get(url) {
            if let Some(town) = parse_ip_geo(&json) {
                write_cached_town(&town);
                return Some(town);
            }
        }
    }
    None
}

/// Fetch live weather for `town` synchronously (call on a worker thread).
/// Uses Open-Meteo first, falls back to MET Norway automatically on HTTP/timeout errors,
/// and persists successful snapshots to `weather-cache.json` for 0 ms startup hydration.
pub fn fetch(town: &Town) -> Option<CurrentWeather> {
    let cur = crate::web::get(&forecast_url(town.lat, town.lon))
        .ok()
        .and_then(|json| feeds::weather(&json))
        .map(|full| CurrentWeather {
            town: town.name.clone(),
            temp_c: full.temp,
            feels_c: full.feels,
            sky: full.sky,
            day: full.day,
            condition: condition_label(full.sky),
            full,
        })
        .or_else(|| fetch_met_no(town))?;
    save_cached(town, &cur);
    Some(cur)
}

/// Fetch live weather for `town`, or auto-detect the local city via `detect_town()` when `None`.
pub fn fetch_or_detect(town: Option<&Town>) -> Option<(Town, CurrentWeather)> {
    let resolved = match town {
        Some(t) => t.clone(),
        None => detect_town()?,
    };
    let cur = fetch(&resolved)?;
    Some((resolved, cur))
}

/// Search towns by name via Open-Meteo Geocoding API (call on a worker thread).
pub fn search_towns(query: &str, lang: &str) -> Vec<Town> {
    let lang = lang.split('-').next().unwrap_or("en");
    let url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?count=6&language={lang}&name={}",
        lumo_core::search::encode(query)
    );
    crate::web::get(&url).map(|j| feeds::towns(&j)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_valid_open_meteo_url_and_labels() {
        let u = forecast_url(25.6866, -100.3161);
        assert!(u.starts_with("https://api.open-meteo.com/v1/forecast?"));
        assert!(u.contains("latitude=25.687") && u.contains("longitude=-100.316"));
        assert_eq!(condition_label(Sky::Clear), "Clear");
        assert_eq!(condition_label(Sky::Rain), "Rain");
        assert_eq!(condition_label(Sky::Storm), "Storm");
    }

    #[test]
    fn parses_geojs_and_ipwhois_payloads() {
        let geojs = r#"{"organization_name":"ISP","region":"Nuevo Leon","accuracy":20,"asn":1234,"city":"Monterrey","country":"Mexico","latitude":"25.6866","longitude":"-100.3161"}"#;
        let t = parse_ip_geo(geojs).unwrap();
        assert_eq!(t.name, "Monterrey");
        assert_eq!(t.region, "Nuevo Leon, Mexico");
        assert!((t.lat - 25.6866).abs() < 0.001);
        assert!((t.lon - (-100.3161)).abs() < 0.001);

        let ipwho = r#"{"ip":"1.2.3.4","success":true,"city":"Austin","region":"Texas","country":"United States","latitude":30.2672,"longitude":-97.7431}"#;
        let t2 = parse_ip_geo(ipwho).unwrap();
        assert_eq!(t2.name, "Austin");
        assert_eq!(t2.region, "Texas, United States");
        assert!((t2.lat - 30.2672).abs() < 0.001);

        let failed = r#"{"success":false,"message":"reserved range"}"#;
        assert!(parse_ip_geo(failed).is_none());
    }
}
