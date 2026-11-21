//! One way out to the web: named honestly as `mycylic/0.1`, TLS by rustls (ring), paced, and
//! patient when a server says it is busy. Mycylic never disguises itself to get past a bot check.

use std::time::Duration;

use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::Result;

pub const USER_AGENT: &str = concat!(
    "mycylic/",
    env!("CARGO_PKG_VERSION_MAJOR"),
    ".",
    env!("CARGO_PKG_VERSION_MINOR")
);

pub fn client() -> Result<reqwest::Client> {
    // reqwest is built without a TLS provider of its own; ring is installed once, here.
    let _ = rustls::crypto::ring::default_provider().install_default();
    Ok(reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        .build()?)
}

/// Spaces requests to one host out, so no two start closer together than `gap`.
pub struct Pace {
    gap: Duration,
    next: Mutex<Option<Instant>>,
}

impl Pace {
    pub fn new(gap: Duration) -> Pace {
        Pace {
            gap,
            next: Mutex::new(None),
        }
    }

    /// No pause for a server on this machine (tests, a local node); otherwise `gap`.
    pub fn for_url(url: &str, gap: Duration) -> Pace {
        let local = ["http://127.0.0.1", "http://localhost", "http://[::1]"]
            .iter()
            .any(|p| url.starts_with(p));
        Pace::new(if local { Duration::ZERO } else { gap })
    }

    pub async fn wait(&self) {
        if self.gap.is_zero() {
            return;
        }
        let at = {
            let mut next = self.next.lock().await;
            let now = Instant::now();
            let at = next.map_or(now, |n| n.max(now));
            *next = Some(at + self.gap);
            at
        };
        tokio::time::sleep_until(at).await;
    }
}

/// How long a busy server asks for: `Retry-After` or `x-ratelimit-reset`, in seconds.
pub fn asked_wait(h: &reqwest::header::HeaderMap) -> Option<Duration> {
    ["retry-after", "x-ratelimit-reset"]
        .iter()
        .find_map(|name| {
            let secs = h.get(*name)?.to_str().ok()?.trim().parse::<u64>().ok()?;
            Some(Duration::from_secs(secs.clamp(1, 60)))
        })
}

/// 1, 2, 4, 8, 16, then 30 seconds.
pub fn backoff(attempt: u32) -> Duration {
    Duration::from_secs((1u64 << attempt.min(5)).min(30))
}

/// How long to wait before trying again: what the server asks, but never less than the backoff,
/// so a server that keeps saying "one second" while still refusing gets about a minute in all.
pub fn patience(asked: Option<Duration>, attempt: u32) -> Duration {
    asked.unwrap_or_default().max(backoff(attempt))
}

/// The host of a URL, for messages.
pub fn host(url: &str) -> &str {
    let rest = url.split("://").nth(1).unwrap_or(url);
    rest.split(['/', '?']).next().unwrap_or(rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_itself_plainly() {
        assert_eq!(USER_AGENT, "mycylic/0.1");
        assert_eq!(host("https://mainnet.base.org/x?y"), "mainnet.base.org");
        assert_eq!(backoff(0), Duration::from_secs(1));
        assert_eq!(backoff(9), Duration::from_secs(30));
        assert_eq!(
            patience(Some(Duration::from_secs(1)), 3),
            Duration::from_secs(8)
        );
        assert_eq!(
            patience(Some(Duration::from_secs(20)), 0),
            Duration::from_secs(20)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn paces_requests() {
        let p = Pace::new(Duration::from_millis(250));
        let t0 = Instant::now();
        for _ in 0..4 {
            p.wait().await;
        }
        assert_eq!(t0.elapsed(), Duration::from_millis(750));
        let local = Pace::for_url("http://127.0.0.1:9/", Duration::from_secs(5));
        local.wait().await;
        local.wait().await;
        assert_eq!(t0.elapsed(), Duration::from_millis(750));
    }
}
