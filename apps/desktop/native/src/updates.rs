//! GitHub release update checks.

use std::time::Duration;

use semver::Version;
use serde::Deserialize;

pub const AUTHOR: &str = "juliusechndr";
pub const AUTHOR_URL: &str = "https://github.com/juliusechndr";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const LATEST_RELEASE_URL: &str = "https://api.github.com/repos/juliusechndr/drift/releases/latest";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available { version: String, url: String },
    Failed(String),
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
}

/// Fetches the latest GitHub release and compares it with this build.
///
/// Intended to run on a background thread; this blocks for at most the HTTP timeout.
pub fn check_latest() -> UpdateState {
    match fetch_latest() {
        Ok((tag_name, url)) => match evaluate(CURRENT_VERSION, &tag_name, &url) {
            Ok(state) => state,
            Err(error) => UpdateState::Failed(error),
        },
        Err(error) => UpdateState::Failed(error),
    }
}

fn fetch_latest() -> Result<(String, String), String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .build();
    let response = agent
        .get(LATEST_RELEASE_URL)
        .set("Accept", "application/vnd.github+json")
        .set("User-Agent", &format!("drift-desktop/{CURRENT_VERSION}"))
        .call()
        .map_err(|error| error.to_string())?;
    let body = response.into_string().map_err(|error| error.to_string())?;
    parse_release(&body)
}

fn parse_release(body: &str) -> Result<(String, String), String> {
    let release: Release =
        serde_json::from_str(body).map_err(|error| format!("invalid GitHub response: {error}"))?;
    Ok((release.tag_name, release.html_url))
}

fn evaluate(current: &str, tag_name: &str, url: &str) -> Result<UpdateState, String> {
    let current =
        Version::parse(current).map_err(|error| format!("invalid app version: {error}"))?;
    let tag = tag_name.trim();
    let latest = Version::parse(tag.trim_start_matches(['v', 'V']))
        .map_err(|error| format!("invalid release tag: {error}"))?;
    if latest > current {
        Ok(UpdateState::Available {
            version: format!("v{latest}"),
            url: url.to_owned(),
        })
    } else {
        Ok(UpdateState::UpToDate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_latest_release_response() {
        let body = r#"{
            "tag_name": "v0.1.2",
            "html_url": "https://github.com/juliusechndr/drift/releases/tag/v0.1.2",
            "name": "Drift v0.1.2"
        }"#;
        let (tag, url) = parse_release(body).unwrap();
        assert_eq!(tag, "v0.1.2");
        assert_eq!(
            url,
            "https://github.com/juliusechndr/drift/releases/tag/v0.1.2"
        );
    }

    #[test]
    fn rejects_malformed_release_responses() {
        assert!(parse_release("not json").is_err());
        assert!(parse_release(r#"{"tag_name": "v0.1.2"}"#).is_err());
    }

    #[test]
    fn newer_tag_reports_an_available_update() {
        let state = evaluate("0.1.1", "v0.1.2", "https://example.test/release").unwrap();
        assert_eq!(
            state,
            UpdateState::Available {
                version: "v0.1.2".to_owned(),
                url: "https://example.test/release".to_owned(),
            }
        );
    }

    #[test]
    fn same_or_older_tag_is_up_to_date() {
        assert_eq!(
            evaluate("0.1.1", "v0.1.1", "https://example.test").unwrap(),
            UpdateState::UpToDate
        );
        assert_eq!(
            evaluate("0.1.1", "v0.1.0", "https://example.test").unwrap(),
            UpdateState::UpToDate
        );
        assert_eq!(
            evaluate("0.1.1", "0.1.1", "https://example.test").unwrap(),
            UpdateState::UpToDate
        );
    }

    #[test]
    fn invalid_tags_and_versions_fail_cleanly() {
        assert!(evaluate("0.1.1", "nightly", "https://example.test").is_err());
        assert!(evaluate("not-a-version", "v0.1.2", "https://example.test").is_err());
    }
}
