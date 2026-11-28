use std::collections::HashSet;
use url::Url;

/// Lightweight, zero-bloat domain & tracker blocker designed to cut V8/renderer RAM.
pub struct AdBlocker {
    blocked_domains: HashSet<&'static str>,
}

impl Default for AdBlocker {
    fn default() -> Self {
        Self::new()
    }
}

impl AdBlocker {
    pub fn new() -> Self {
        let domains: &[&'static str] = &[
            "doubleclick.net",
            "googlesyndication.com",
            "googleadservices.com",
            "google-analytics.com",
            "googletagmanager.com",
            "adservice.google.com",
            "connect.facebook.net",
            "pixel.facebook.com",
            "ads.twitter.com",
            "analytics.twitter.com",
            "bat.bing.com",
            "criteo.com",
            "outbrain.com",
            "taboola.com",
            "scorecardresearch.com",
            "quantserve.com",
            "hotjar.com",
            "mixpanel.com",
            "segment.io",
            "adsrvr.org",
            "adnxs.com",
            "pubmatic.com",
            "rubiconproject.com",
            "openx.net",
            "casalemedia.com",
            "amazon-adsystem.com",
            "moatads.com",
            "chartbeat.com",
            "omtrdc.net",
            "demdex.net",
        ];

        Self {
            blocked_domains: domains.iter().copied().collect(),
        }
    }

    /// Returns `true` if the URL host matches a blocked domain or any of its parent domains.
    pub fn is_blocked(&self, raw_url: &str) -> bool {
        let Ok(parsed) = Url::parse(raw_url) else {
            return false;
        };
        let Some(host) = parsed.host_str() else {
            return false;
        };

        let host_lower = host.to_ascii_lowercase();
        let mut slice = host_lower.as_str();
        loop {
            if self.blocked_domains.contains(slice) {
                return true;
            }
            match slice.split_once('.') {
                Some((_, rest)) => slice = rest,
                None => return false,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_exact_and_subdomains() {
        let blocker = AdBlocker::new();
        assert!(blocker.is_blocked("https://doubleclick.net/pixel"));
        assert!(blocker.is_blocked("https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js"));
        assert!(blocker.is_blocked("https://WWW.GOOGLE-ANALYTICS.COM/collect"));
        assert!(!blocker.is_blocked("https://duckduckgo.com/"));
        assert!(!blocker.is_blocked("https://github.com/"));
    }
}
