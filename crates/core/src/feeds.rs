//! Parsers for the few things that come from the network, and for Steam's own files.
use crate::date::Date;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Town {
    pub name: String,
    pub region: String,
    pub lat: f64,
    pub lon: f64,
}

/// Open-Meteo's geocoding answer: every town of that name, so the user can pick.
pub fn towns(json: &str) -> Vec<Town> {
    let v: Value = serde_json::from_str(json).unwrap_or_default();
    let s = |x: &Value, k: &str| x.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let region = [s(t, "admin1"), s(t, "country")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(", ");
            Some(Town { name: s(t, "name"), region, lat: t["latitude"].as_f64()?, lon: t["longitude"].as_f64()? })
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sky {
    Clear,
    Partly,
    Cloudy,
    Fog,
    Rain,
    Snow,
    Storm,
}

pub fn sky(code: i64) -> Sky {
    match code {
        0 | 1 => Sky::Clear,
        2 => Sky::Partly,
        45 | 48 => Sky::Fog,
        51..=67 | 80..=82 => Sky::Rain,
        71..=77 | 85 | 86 => Sky::Snow,
        95.. => Sky::Storm,
        _ => Sky::Cloudy,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Weather {
    pub temp: f32,
    pub feels: f32,
    pub wind: f32,
    pub humidity: f32,
    pub sky: Sky,
    pub day: bool,
    /// Local hour, temperature, sky, chance of rain.
    pub hours: Vec<(u8, f32, Sky, f32)>,
    /// Date, low, high, sky.
    pub days: Vec<(Date, f32, f32, Sky)>,
}

pub fn weather(json: &str) -> Option<Weather> {
    let v: Value = serde_json::from_str(json).ok()?;
    let c = v.get("current")?;
    let f = |x: &Value| x.as_f64().unwrap_or(0.0) as f32;
    let now = c["time"].as_str()?;
    let h = &v["hourly"];
    let hours = h["time"]
        .as_array()?
        .iter()
        .enumerate()
        .filter(|(_, t)| t.as_str().is_some_and(|t| t >= now.get(..13).unwrap_or(now)))
        .take(24)
        .filter_map(|(i, t)| Some((t.as_str()?.get(11..13)?.parse().ok()?, f(&h["temperature_2m"][i]), sky(h["weather_code"][i].as_i64()?), f(&h["precipitation_probability"][i]))))
        .collect();
    let d = &v["daily"];
    let days = d["time"]
        .as_array()?
        .iter()
        .enumerate()
        .filter_map(|(i, t)| Some((Date::parse(t.as_str()?)?, f(&d["temperature_2m_min"][i]), f(&d["temperature_2m_max"][i]), sky(d["weather_code"][i].as_i64()?))))
        .collect();
    Some(Weather {
        temp: f(&c["temperature_2m"]),
        feels: f(&c["apparent_temperature"]),
        wind: f(&c["wind_speed_10m"]),
        humidity: f(&c["relative_humidity_2m"]),
        sky: sky(c["weather_code"].as_i64()?),
        day: c["is_day"].as_i64() != Some(0),
        hours,
        days,
    })
}

fn met_no_sky(symbol: &str) -> (Sky, bool) {
    let day = !symbol.ends_with("_night");
    let base = symbol.split('_').next().unwrap_or(symbol);
    let s = if base.contains("thunder") {
        Sky::Storm
    } else if base.contains("snow") {
        Sky::Snow
    } else if base.contains("rain") || base.contains("drizzle") || base.contains("sleet") || base.contains("showers") {
        Sky::Rain
    } else if base.contains("fog") {
        Sky::Fog
    } else if base == "cloudy" {
        Sky::Cloudy
    } else if base == "fair" || base == "partlycloudy" {
        Sky::Partly
    } else {
        Sky::Clear
    };
    (s, day)
}

/// Fallback parser for MET Norway `locationforecast/2.0/compact` JSON payloads.
pub fn weather_met_no(json: &str) -> Option<Weather> {
    let v: Value = serde_json::from_str(json).ok()?;
    let series = v.get("properties")?.get("timeseries")?.as_array()?;
    let first = series.first()?;
    let details = first.get("data")?.get("instant")?.get("details")?;
    let temp = details.get("air_temperature")?.as_f64()? as f32;
    let wind_ms = details.get("wind_speed").and_then(Value::as_f64).unwrap_or(0.0) as f32;
    let wind = wind_ms * 3.6;
    let humidity = details.get("relative_humidity").and_then(Value::as_f64).unwrap_or(50.0) as f32;
    // Mild wind-chill approximation when wind >= 5 km/h & cool, otherwise matches air temp.
    let feels = if temp <= 12.0 && wind >= 5.0 {
        13.12 + 0.6215 * temp - 11.37 * wind.powf(0.16) + 0.3965 * temp * wind.powf(0.16)
    } else {
        temp
    };
    let sym = first
        .pointer("/data/next_1_hours/summary/symbol_code")
        .or_else(|| first.pointer("/data/next_6_hours/summary/symbol_code"))
        .or_else(|| first.pointer("/data/next_12_hours/summary/symbol_code"))
        .and_then(Value::as_str)
        .unwrap_or("fair_day");
    let (sky_now, day) = met_no_sky(sym);

    let mut hours = Vec::new();
    let mut day_buckets: Vec<(Date, f32, f32, Sky, u8)> = Vec::new();
    for entry in series {
        let Some(ts) = entry.get("time").and_then(Value::as_str) else { continue };
        let Some(det) = entry.pointer("/data/instant/details") else { continue };
        let t = det.get("air_temperature").and_then(Value::as_f64).unwrap_or(temp as f64) as f32;
        let esym = entry
            .pointer("/data/next_1_hours/summary/symbol_code")
            .or_else(|| entry.pointer("/data/next_6_hours/summary/symbol_code"))
            .or_else(|| entry.pointer("/data/next_12_hours/summary/symbol_code"))
            .and_then(Value::as_str)
            .unwrap_or(sym);
        let (esky, _) = met_no_sky(esym);
        let precip = entry
            .pointer("/data/next_1_hours/details/precipitation_amount")
            .or_else(|| entry.pointer("/data/next_6_hours/details/precipitation_amount"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as f32;
        if hours.len() < 24 {
            let hr = ts.get(11..13).and_then(|s| s.parse::<u8>().ok()).unwrap_or(0);
            let prob = if precip > 0.0 { (precip * 40.0).clamp(20.0, 95.0) } else { 0.0 };
            hours.push((hr, t, esky, prob));
        }
        if let Some(date) = ts.get(..10).and_then(Date::parse) {
            let hr = ts.get(11..13).and_then(|s| s.parse::<u8>().ok()).unwrap_or(0);
            let rank = match esky {
                Sky::Storm => 6,
                Sky::Snow => 5,
                Sky::Rain => 4,
                Sky::Fog => 3,
                Sky::Cloudy => 2,
                Sky::Partly => 1,
                Sky::Clear => 0,
            };
            if let Some(b) = day_buckets.iter_mut().find(|b| b.0 == date) {
                b.1 = b.1.min(t);
                b.2 = b.2.max(t);
                // Prefer daytime / more expressive sky for the daily icon.
                if (11..=16).contains(&hr) && rank >= b.4 || rank > b.4 {
                    b.3 = esky;
                    b.4 = rank;
                }
            } else if day_buckets.len() < 7 {
                day_buckets.push((date, t, t, esky, rank));
            }
        }
    }
    let days = day_buckets.into_iter().map(|(d, lo, hi, s, _)| (d, lo, hi, s)).collect();
    Some(Weather { temp, feels, wind, humidity, sky: sky_now, day, hours, days })
}

/// The public contributions calendar of a GitHub profile: `(date, level 0-4, count)`, oldest first.
pub fn contributions(html: &str) -> Vec<(Date, u8, u32)> {
    let attr = |tag: &str, k: &str| -> Option<String> {
        let s = tag.find(&format!("{k}=\""))? + k.len() + 2;
        Some(tag[s..].split('"').next()?.to_string())
    };
    let mut counts = std::collections::HashMap::new();
    for t in html.split("<tool-tip").skip(1) {
        let (Some(id), Some(text)) = (attr(t.split('>').next().unwrap_or(""), "for"), t.split('>').nth(1)) else { continue };
        let n = text.trim_start().split(' ').next().unwrap_or("").replace(',', "").parse::<u32>().unwrap_or(0);
        counts.insert(id, n);
    }
    let mut out: Vec<_> = html
        .split("<td")
        .skip(1)
        .filter_map(|t| {
            let tag = t.split('>').next()?;
            let date = Date::parse(&attr(tag, "data-date")?)?;
            let n = attr(tag, "id").and_then(|id| counts.get(&id).copied()).unwrap_or(0);
            Some((date, attr(tag, "data-level")?.parse().ok()?, n))
        })
        .collect();
    out.sort();
    out
}

/// `"key" "value"` pairs anywhere in a Valve KeyValues file.
pub fn vdf<'a>(text: &'a str, key: &str) -> Vec<&'a str> {
    text.lines()
        .filter_map(|l| {
            let mut q = l.split('"');
            q.next()?;
            let k = q.next()?;
            q.next()?;
            let v = q.next()?;
            k.eq_ignore_ascii_case(key).then_some(v)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picks_a_london() {
        let t = towns(
            r#"{"results":[{"name":"London","admin1":"England","country":"United Kingdom","latitude":51.5,"longitude":-0.1},{"name":"London","admin1":"Ontario","country":"Canada","latitude":42.9,"longitude":-81.2}]}"#,
        );
        assert_eq!(t[1].region, "Ontario, Canada");
        assert!(towns("{}").is_empty() && towns("x").is_empty());
    }
    #[test]
    fn reads_weather() {
        let w = weather(
            r#"{"current":{"time":"2026-12-24T11:15","temperature_2m":5.1,"apparent_temperature":2.0,"wind_speed_10m":9,"relative_humidity_2m":80,"weather_code":61,"is_day":1},
          "hourly":{"time":["2026-12-24T10:00","2026-12-24T11:00","2026-12-24T12:00"],"temperature_2m":[4,5,6],"weather_code":[3,61,0],"precipitation_probability":[1,2,3]},
          "daily":{"time":["2026-12-24"],"temperature_2m_min":[1],"temperature_2m_max":[7],"weather_code":[95]}}"#,
        )
        .unwrap();
        assert_eq!((w.sky, w.hours.len(), w.hours[0].0, w.days[0].3), (Sky::Rain, 2, 11, Sky::Storm));
        assert!(weather("{}").is_none());
    }
    #[test]
    fn reads_met_no_weather() {
        let w = weather_met_no(
            r#"{"properties":{"timeseries":[
                {"time":"2027-01-02T00:00:00Z","data":{"instant":{"details":{"air_temperature":20.1,"relative_humidity":62.0,"wind_speed":2.0}},"next_1_hours":{"summary":{"symbol_code":"clearsky_night"},"details":{"precipitation_amount":0.0}}}},
                {"time":"2027-01-02T12:00:00Z","data":{"instant":{"details":{"air_temperature":24.5,"relative_humidity":45.0,"wind_speed":3.5}},"next_1_hours":{"summary":{"symbol_code":"partlycloudy_day"},"details":{"precipitation_amount":0.0}}}},
                {"time":"2027-01-03T12:00:00Z","data":{"instant":{"details":{"air_temperature":14.0,"relative_humidity":80.0,"wind_speed":5.0}},"next_1_hours":{"summary":{"symbol_code":"lightrain_day"},"details":{"precipitation_amount":1.2}}}}
            ]}}"#,
        )
        .unwrap();
        assert_eq!((w.sky, w.day, w.hours.len(), w.days.len()), (Sky::Clear, false, 3, 2));
        assert!((w.temp - 20.1).abs() < 0.01);
        assert!((w.wind - 7.2).abs() < 0.01);
        assert_eq!(w.days[0].3, Sky::Partly);
        assert!((w.days[0].1 - 20.1).abs() < 0.01 && (w.days[0].2 - 24.5).abs() < 0.01);
        assert_eq!(w.days[1].3, Sky::Rain);
        assert!(weather_met_no("{}").is_none());
    }
    #[test]
    fn reads_contributions() {
        let h = r#"<td data-date="2026-12-24" id="d-0-1" data-level="3" role="x"></td><td data-date="2026-12-23" id="d-0-0" data-level="0"></td>
          <tool-tip id="t1" for="d-0-1" x>13 contributions on December 24th.</tool-tip><tool-tip for="d-0-0">No contributions on December 23rd.</tool-tip>"#;
        assert_eq!(contributions(h), [(Date::new(2026, 12, 23), 0, 0), (Date::new(2026, 12, 24), 3, 13)]);
    }
    #[test]
    fn reads_steam() {
        assert_eq!(vdf("\"AppState\"\n{\n\t\"appid\"\t\t\"322170\"\n\t\"name\"\t\t\"Geometry Dash\"\n}", "name"), ["Geometry Dash"]);
    }
}
