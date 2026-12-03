//! Metadata exiftool can read from a local file, when exiftool is installed.
use crate::meta::Meta;
use crate::tools;
use serde_json::Value;
use std::path::Path;
use std::process::Command;

pub enum Read {
    Meta(Meta),
    Missing(String),
    Failed(String),
}

pub fn read(path: &Path) -> Read {
    if !tools::installed("exiftool") {
        return Read::Missing(tools::missing("exiftool"));
    }
    let output = match Command::new("exiftool").arg("-j").arg(path).output() {
        Ok(output) => output,
        Err(error) => return Read::Failed(format!("exiftool: {error}")),
    };
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        let line = err.lines().next().unwrap_or("exiftool failed");
        return Read::Failed(format!("exiftool: {line}"));
    }
    match serde_json::from_slice::<Value>(&output.stdout) {
        Ok(value) => Read::Meta(from_json(&value)),
        Err(error) => Read::Failed(format!("exiftool JSON: {error}")),
    }
}

/// The first object in `exiftool -j` output.
pub fn from_json(value: &Value) -> Meta {
    let object = value
        .as_array()
        .and_then(|items| items.first())
        .unwrap_or(value);
    let mut meta = Meta::new();
    let put = |meta: &mut Meta, key: &str, names: &[&str]| {
        for name in names {
            if let Some(text) = object.get(*name).and_then(Value::as_str) {
                let text = text.trim();
                if !text.is_empty() {
                    meta.insert(key.into(), text.to_string());
                    return;
                }
            }
        }
    };
    put(&mut meta, "title", &["Title", "Headline"]);
    put(
        &mut meta,
        "description",
        &["Description", "ImageDescription", "Comment"],
    );
    put(
        &mut meta,
        "date",
        &["CreateDate", "DateTimeOriginal", "MediaCreateDate"],
    );
    put(&mut meta, "comment", &["Comment", "UserComment"]);
    put(&mut meta, "artist", &["Artist", "Creator", "By-line"]);
    put(&mut meta, "copyright", &["Copyright", "Rights"]);
    put(
        &mut meta,
        "keywords",
        &["Keywords", "Subject", "HierarchicalSubject"],
    );
    put(&mut meta, "camera_make", &["Make"]);
    put(&mut meta, "camera_model", &["Model", "CameraModelName"]);
    put(&mut meta, "lens", &["LensID", "LensModel", "Lens"]);
    put(&mut meta, "orientation", &["Orientation"]);
    // Numeric or string dimensions (exiftool -j may use either).
    for (key, names) in [
        ("width", ["ImageWidth", "ExifImageWidth"] as [&str; 2]),
        ("height", ["ImageHeight", "ExifImageHeight"]),
    ] {
        for name in names {
            if let Some(n) = object.get(name).and_then(Value::as_i64) {
                meta.insert(key.into(), n.to_string());
                break;
            }
            if let Some(t) = object
                .get(name)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
            {
                meta.insert(key.into(), t.to_string());
                break;
            }
        }
    }
    if let Some((lat, lon)) = gps(object) {
        meta.insert("lat".into(), format!("{lat}"));
        meta.insert("lon".into(), format!("{lon}"));
    }
    if let Some(date) = meta.get("date").cloned()
        && let Some(year) = date
            .get(..4)
            .filter(|year| year.bytes().all(|b| b.is_ascii_digit()))
    {
        meta.entry("year".into())
            .or_insert_with(|| year.to_string());
    }
    meta
}

/// Latitude and longitude from common exiftool field names, as decimal degrees (WGS84).
fn gps(object: &Value) -> Option<(f64, f64)> {
    let lat = coord(object, "GPSLatitude", "GPSLatitudeRef", true)?;
    let lon = coord(object, "GPSLongitude", "GPSLongitudeRef", false)?;
    if (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) {
        Some((lat, lon))
    } else {
        None
    }
}

fn coord(object: &Value, name: &str, ref_name: &str, north_south: bool) -> Option<f64> {
    let refer = object.get(ref_name).and_then(Value::as_str).unwrap_or("");
    let raw = object.get(name)?;
    let mut v = if let Some(n) = raw.as_f64() {
        n
    } else if let Some(n) = raw.as_i64() {
        n as f64
    } else {
        raw.as_str()?
            .split_whitespace()
            .next()?
            .trim_end_matches(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+'))
            .parse()
            .ok()?
    };
    let r = refer.to_ascii_uppercase();
    let negative = if north_south {
        r.starts_with('S')
    } else {
        r.starts_with('W')
    };
    if negative {
        v = -v.abs();
    }
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exiftool_json_fills_title_and_date() {
        let meta = from_json(&json!([{
            "Title": "Mountain",
            "CreateDate": "2019:04:01 12:00:00",
            "Comment": "https://x.com/nasa/status/42"
        }]));
        assert_eq!(meta["title"], "Mountain");
        assert_eq!(meta["year"], "2019");
        assert!(meta["comment"].contains("status/42"));
    }

    #[test]
    fn photo_exif_fills_camera_and_gps() {
        let meta = from_json(&json!([{
            "Title": "Harbour",
            "DateTimeOriginal": "2020:06:01 10:00:00",
            "Make": "OM",
            "Model": "OM-1",
            "ImageWidth": 4000,
            "ImageHeight": 3000,
            "GPSLatitude": 35.0,
            "GPSLatitudeRef": "N",
            "GPSLongitude": 135.7,
            "GPSLongitudeRef": "E",
            "Artist": "A Photographer"
        }]));
        assert_eq!(meta["title"], "Harbour");
        assert_eq!(meta["year"], "2020");
        assert_eq!(meta["camera_make"], "OM");
        assert_eq!(meta["camera_model"], "OM-1");
        assert_eq!(meta["width"], "4000");
        assert_eq!(meta["height"], "3000");
        assert_eq!(meta["artist"], "A Photographer");
        assert_eq!(meta["lat"], "35");
        assert_eq!(meta["lon"], "135.7");
        let south = from_json(&json!([{
            "GPSLatitude": "12.5",
            "GPSLatitudeRef": "S",
            "GPSLongitude": "45.0",
            "GPSLongitudeRef": "W"
        }]));
        assert_eq!(south["lat"], "-12.5");
        assert_eq!(south["lon"], "-45");
    }
}
