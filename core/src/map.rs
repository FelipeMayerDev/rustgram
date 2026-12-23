//! OpenStreetMap for the location picker: map tiles and place search. Nothing
//! is asked until the picker opens; requests go through the user's proxy.

use std::path::Path;
use std::time::Duration;

use serde::Deserialize;

use crate::error::UiError;
use crate::proxy::ProxyConfig;
use crate::update::get_small;

pub const MAX_ZOOM: u8 = 18;
const TIMEOUT: Duration = Duration::from_secs(15);
/// The tile servers ask for a local copy and few connections at a time.
const KEEP: Duration = Duration::from_secs(30 * 24 * 60 * 60);
static CONNECTIONS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    pub lat: f64,
    pub long: f64,
}

async fn get(proxy: &ProxyConfig, url: &str) -> Result<Vec<u8>, UiError> {
    tokio::time::timeout(TIMEOUT, get_small(proxy, url))
        .await
        .map_err(|_| UiError::new("MAP_TIMEOUT", "the map server did not answer in time"))?
}

/// The PNG of tile `x`/`y` at zoom `z`.
pub async fn tile(proxy: &ProxyConfig, cache_dir: &Path, (z, x, y): (u8, u32, u32)) -> Result<Vec<u8>, UiError> {
    if z > MAX_ZOOM || x >> z != 0 || y >> z != 0 {
        return Err(UiError::new("BAD_REQUEST", "no such tile"));
    }
    let dir = cache_dir.join("map");
    let path = dir.join(format!("{z}-{x}-{y}.png"));
    let fresh = std::fs::metadata(&path)
        .and_then(|meta| meta.modified())
        .is_ok_and(|at| at.elapsed().is_ok_and(|age| age < KEEP));
    if fresh && let Ok(bytes) = std::fs::read(&path) {
        return Ok(bytes);
    }
    let _permit = CONNECTIONS.acquire().await;
    let bytes = get(proxy, &format!("https://tile.openstreetmap.org/{z}/{x}/{y}.png")).await?;
    // The picker works without the copy.
    let _ = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, &bytes));
    Ok(bytes)
}

/// Places called `query`, the best match first.
pub async fn search(proxy: &ProxyConfig, query: &str, language: &str) -> Result<Vec<Place>, UiError> {
    let url = format!(
        "https://nominatim.openstreetmap.org/search?format=jsonv2&limit=6&accept-language={}&q={}",
        percent(language),
        percent(query.trim()),
    );
    places(&get(proxy, &url).await?)
}

fn places(body: &[u8]) -> Result<Vec<Place>, UiError> {
    #[derive(Deserialize)]
    struct Raw {
        display_name: String,
        lat: String,
        lon: String,
    }
    let found: Vec<Raw> = serde_json::from_slice(body).map_err(|e| UiError::new("MAP_FAILED", e.to_string()))?;
    Ok(found
        .into_iter()
        .filter_map(|raw| Some(Place { lat: raw.lat.parse().ok()?, long: raw.lon.parse().ok()?, name: raw.display_name }))
        .filter(|place| place.lat.abs() <= 90.0 && place.long.abs() <= 180.0)
        .collect())
}

fn percent(text: &str) -> String {
    text.bytes()
        .map(|b| if b.is_ascii_alphanumeric() { char::from(b).to_string() } else { format!("%{b:02X}") })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_places_and_escapes_the_query() {
        assert_eq!(percent("Praça & 1"), "Pra%C3%A7a%20%26%201");
        let found = places(br#"[{"display_name":"Praia","lat":"-22.97","lon":"-43.18","x":1},{"display_name":"bad","lat":"x","lon":"0"}]"#).unwrap();
        assert_eq!(found, [Place { name: "Praia".into(), lat: -22.97, long: -43.18 }]);
        assert!(places(b"<html>").is_err());
    }

    #[tokio::test]
    #[ignore = "asks OpenStreetMap"]
    async fn downloads_a_tile_and_finds_a_place() {
        let dir = std::env::temp_dir().join(format!("rustgram-map-{}", std::process::id()));
        let proxy = ProxyConfig::default();
        let bytes = tile(&proxy, &dir, (1, 0, 1)).await.unwrap();
        assert!(bytes.starts_with(b"\x89PNG"));
        assert_eq!(std::fs::read(dir.join("map/1-0-1.png")).unwrap(), bytes);
        assert!(tile(&proxy, &dir, (1, 2, 0)).await.is_err());
        std::fs::remove_dir_all(&dir).unwrap();
        let found = search(&proxy, "Cristo Redentor", "pt-BR").await.unwrap();
        assert!((found[0].lat + 22.95).abs() < 0.1, "{found:?}");
    }
}
