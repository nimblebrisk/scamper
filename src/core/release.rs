//! Finds out whether a newer Scamper has been released.

use serde::Deserialize;

use super::net;

const LATEST: &str = "https://api.github.com/repos/nimblebrisk/scamper/releases/latest";

#[derive(Clone, Debug, Deserialize)]
pub struct Release {
    #[serde(rename = "tag_name")]
    pub version: String,
    #[serde(rename = "html_url")]
    pub page: String,
}

/// The newest release, if it's newer than this copy. Failing is the same as finding
/// nothing: nobody needs to hear that a check they didn't ask for went wrong.
pub fn newer() -> Option<Release> {
    let mut release: Release = net::get_json(LATEST, &[]).ok()?;
    release.version = release.version.trim_start_matches('v').to_owned();
    let newer = numbers(&release.version)? > numbers(env!("CARGO_PKG_VERSION"))?;
    (newer && release.page.starts_with("https://github.com/")).then_some(release)
}

fn numbers(version: &str) -> Option<Vec<u32>> {
    version.split('.').map(|part| part.parse().ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::numbers;

    #[test]
    fn compares_versions_as_numbers() {
        assert!(numbers("0.10.0") > numbers("0.9.3"));
        assert!(numbers("1.0.0") > numbers("0.99.0"));
        assert_eq!(numbers("1.0.0-beta"), None);
    }
}
