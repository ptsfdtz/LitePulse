//! Resolve the latest stable tag without following redirects or using remote download URLs.
use reqwest::{StatusCode, blocking::Client, header::LOCATION, redirect::Policy};
use semver::Version;
use serde::Deserialize;
use std::{
    io::{self, Read},
    time::Duration,
};

const API: &str = "https://api.github.com/repos/ptsfdtz/LitePulse/releases/latest";
const LATEST: &str = "https://github.com/ptsfdtz/LitePulse/releases/latest";
const RELEASES: &str = "https://github.com/ptsfdtz/LitePulse/releases/tag/";
const MAX_RESPONSE: u64 = 256 * 1024;

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

fn stable(tag: &str) -> Option<Version> {
    let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()?;
    (version.pre.is_empty() && version.build.is_empty()).then_some(version)
}

pub(super) fn newer(tag: &str, current: &str) -> bool {
    let (Some(latest), Ok(current)) = (stable(tag), Version::parse(current)) else {
        return false;
    };
    latest.cmp_precedence(&current).is_gt()
}

fn read_release(reader: impl Read) -> io::Result<String> {
    let mut data = Vec::new();
    reader.take(MAX_RESPONSE + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_RESPONSE {
        return Err(io::Error::other("Release metadata too large"));
    }
    let release: Release = serde_json::from_slice(&data)?;
    if release.draft || release.prerelease || stable(&release.tag_name).is_none() {
        return Err(io::Error::other("Expected a stable release"));
    }
    Ok(release.tag_name)
}

fn redirected_tag(location: &str) -> Option<&str> {
    let tag = location
        .strip_prefix(RELEASES)
        .or_else(|| location.strip_prefix("/ptsfdtz/LitePulse/releases/tag/"))?;
    stable(tag)?;
    Some(tag)
}

pub(super) fn fetch() -> Result<String, Box<dyn std::error::Error>> {
    let client = Client::builder()
        .user_agent(concat!("LitePulse/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(12))
        .https_only(true)
        .redirect(Policy::none())
        .build()?;
    // The official Latest permalink identifies the stable tag in a single
    // header, without consuming the public API quota shared by a whole network.
    // Never follow the redirect. Some proxies reject HEAD, so retain the API.
    if let Ok(response) = client.head(LATEST).send()
        && response.status().is_redirection()
        && let Some(location) = response.headers().get(LOCATION)
        && let Ok(location) = location.to_str()
        && let Some(tag) = redirected_tag(location)
    {
        return Ok(tag.to_owned());
    }
    let response = client
        .get(API)
        .header("Accept", "application/vnd.github+json")
        .send()?;
    if response.status() != StatusCode::OK {
        return Err(format!("GitHub returned {}", response.status()).into());
    }
    Ok(read_release(response)?)
}

pub(super) fn url(tag: &str) -> String {
    format!("{RELEASES}{tag}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn versions_use_semver_and_only_stable_tags() {
        assert!(newer("v2.10.0", "2.9.8"));
        assert!(newer("3.0.0", "2.99.999"));
        assert!(newer("v2.3.0", "2.3.0-rc.1"));
        assert!(!newer("v2.3.0", "2.3.0+build.3"));
        assert!(!newer("2.2.0", "2.3.0"));
        for tag in [
            "v3.0.0-beta.2",
            "v3.0.0+test",
            "v3.1",
            "3.1.0/..",
            "v03.1.0",
            "https://example.com",
            "3.1.0\n",
            "",
        ] {
            assert!(!newer(tag, "2.3.0"), "{tag}");
        }
    }

    #[test]
    fn latest_permalink_only_accepts_this_projects_release_tags() {
        assert_eq!(redirected_tag(&format!("{RELEASES}v9.0.1")), Some("v9.0.1"));
        assert_eq!(
            redirected_tag("/ptsfdtz/LitePulse/releases/tag/9.0.1"),
            Some("9.0.1")
        );
        for location in [
            "https://example.com/ptsfdtz/LitePulse/releases/tag/v9.0.1",
            "https://github.com/another/LitePulse/releases/tag/v9.0.1",
            "http://github.com/ptsfdtz/LitePulse/releases/tag/v9.0.1",
            "/ptsfdtz/LitePulse/releases/tag/v9.0.1-rc.1",
            "/ptsfdtz/LitePulse/releases/tag/v9.0.1?next=other",
            "/ptsfdtz/LitePulse/releases/tag/../other",
            "//example.com/ptsfdtz/LitePulse/releases/tag/v9.0.1",
        ] {
            assert_eq!(redirected_tag(location), None);
        }
    }

    #[test]
    fn rejects_invalid_release_metadata_and_ignores_remote_urls() {
        let json = br#"{"tag_name":"v4.1.0","draft":false,"prerelease":false,"html_url":"https://example.com"}"#;
        assert_eq!(read_release(json.as_slice()).unwrap(), "v4.1.0");
        for body in [
            r#"{"tag_name":"v4.1.0","draft":true,"prerelease":false}"#,
            r#"{"tag_name":"v4.1.0","draft":false,"prerelease":true}"#,
            r#"{"tag_name":"v4.1.0-rc.2","draft":false,"prerelease":false}"#,
            r#"{"tag_name":"v4.1.0","prerelease":false}"#,
            r#"{"message":"API rate limit exceeded"}"#,
            "<html>sign in</html>",
        ] {
            assert!(read_release(body.as_bytes()).is_err());
        }
        let oversized = json.as_slice().chain(io::repeat(b' ').take(MAX_RESPONSE));
        assert!(read_release(oversized).is_err());
    }

    #[test]
    #[ignore = "contacts GitHub to validate TLS and the live release response"]
    fn live_release() {
        let started = Instant::now();
        let tag = fetch().unwrap();
        eprintln!("GitHub Latest: {tag} in {:?}", started.elapsed());
        assert!(stable(&tag).is_some());
    }
}
