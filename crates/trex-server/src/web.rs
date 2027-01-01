//! La página del móvil (`trex-web`), dentro del propio programa. La mete `build.rs`.
use trex_core::Asset;

include!(concat!(env!("OUT_DIR"), "/web.rs"));

pub fn file(path: &str) -> Option<Asset> {
    let (name, bytes) = FILES.iter().find(|(name, _)| *name == path)?;
    let mime = if name.ends_with(".html") { "text/html" } else { "application/octet-stream" };
    Some(Asset { bytes: bytes.to_vec(), mime: mime.into() })
}

/// Falta si se compiló sin haber preparado antes la página.
pub fn included() -> bool { !FILES.is_empty() }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_the_page_needs_is_inside() {
        if !included() { return; }
        let page = String::from_utf8(file("remote.html").unwrap().bytes).unwrap();
        let assets: Vec<&str> = page.split(['"', '\'']).filter_map(|text| text.trim_start_matches(['.', '/']).strip_prefix("assets/")).collect();
        assert!(!assets.is_empty());
        // Lo que se puede encoger va comprimido: lo sirve `trex-core` diciéndolo.
        for asset in &assets { assert!(file(&format!("assets/{asset}")).or_else(|| file(&format!("assets/{asset}.gz"))).is_some(), "falta {asset}"); }
        assert!(["js", "wasm", "css"].iter().all(|kind| assets.iter().any(|asset| asset.ends_with(kind))), "{assets:?}");
        assert!(file("remote.webmanifest").is_some() && file("remote-sw.js").is_some() && file("trex.svg").is_some());
    }
}
