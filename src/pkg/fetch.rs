// chun-q6d
//! Downloads: https://, http://, file:// URLs and plain paths.

use sha2::{Digest, Sha256};
use std::io::Read;
use std::time::Duration;

const MAX_BYTES: u64 = 512 * 1024 * 1024;

pub fn fetch(url: &str) -> Result<Vec<u8>, String> {
    if let Some(path) = url.strip_prefix("file://") {
        return std::fs::read(path).map_err(|e| format!("cannot read {path}: {e}"));
    }
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return std::fs::read(url).map_err(|e| format!("cannot read {url}: {e}"));
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(120))
        .user_agent(concat!("chun/", env!("CARGO_PKG_VERSION")))
        .build();
    let resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("download failed: {url}: {e}"))?;
    let mut buf = Vec::new();
    resp.into_reader()
        .take(MAX_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("download failed: {url}: {e}"))?;
    if buf.len() as u64 > MAX_BYTES {
        return Err(format!(
            "download too large (> {} MiB): {url}",
            MAX_BYTES >> 20
        ));
    }
    Ok(buf)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
