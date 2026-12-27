//! Counts attempts, so nobody can guess forever or fill the server up. Also: who is asking, when a proxy is in front.

use parking_lot::Mutex;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

pub struct Limiter {
    max: u32,
    window: Duration,
    seen: Mutex<HashMap<String, (u32, Instant)>>,
}

impl Limiter {
    pub fn new(max: u32, window: Duration) -> Self {
        Limiter { max, window, seen: Default::default() }
    }

    /// How many there were in this window.
    pub fn count(&self, key: &str) -> u32 {
        self.seen.lock().get(key).filter(|(_, since)| since.elapsed() < self.window).map_or(0, |x| x.0)
    }

    /// Count one attempt. Returns whether it was still allowed.
    pub fn hit(&self, key: &str) -> bool {
        let mut seen = self.seen.lock();
        if seen.len() >= 10_000 {
            seen.retain(|_, (_, since)| since.elapsed() < self.window);
            if seen.len() >= 10_000 {
                seen.clear();
            }
        }
        let e = seen.entry(key.to_string()).or_insert((0, Instant::now()));
        if e.1.elapsed() >= self.window {
            *e = (0, Instant::now());
        }
        e.0 = e.0.saturating_add(1);
        e.0 <= self.max
    }

    /// Take one attempt back, because it was a good one.
    pub fn undo(&self, key: &str) {
        if let Some(e) = self.seen.lock().get_mut(key) {
            e.0 = e.0.saturating_sub(1);
        }
    }

    pub fn clear(&self, key: &str) {
        self.seen.lock().remove(key);
    }
}

/// Addresses that belong together count as one: with IPv6, one home has more addresses than anyone could count.
pub fn household(ip: &str) -> String {
    match ip.parse() {
        Ok(IpAddr::V6(v)) => v.segments()[..4].iter().map(|s| format!("{s:x}:")).collect(),
        _ => ip.to_string(),
    }
}

/// Which addresses are the proxy in front of pintu. This machine always is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Proxies(Vec<(IpAddr, u8)>);

impl std::str::FromStr for Proxies {
    type Err = String;
    /// Addresses or networks with commas between them, like 10.0.0.5 or 172.16.0.0/12.
    fn from_str(s: &str) -> Result<Self, String> {
        let one = |x: &str| {
            let (ip, bits) = x.split_once('/').map_or((x, None), |(ip, b)| (ip, Some(b)));
            let ip: IpAddr = ip.parse().ok()?;
            let all = if ip.is_ipv4() { 32 } else { 128 };
            let bits = bits.map_or(Some(all), |b| b.parse().ok())?;
            (bits <= all).then_some((ip, bits))
        };
        s.split(',').map(str::trim).filter(|x| !x.is_empty()).map(|x| one(x).ok_or_else(|| format!("{x} is not an address or a network, like 10.0.0.5 or 172.16.0.0/12"))).collect::<Result<_, _>>().map(Proxies)
    }
}

impl Proxies {
    fn has(&self, ip: IpAddr) -> bool {
        let bits = |ip: IpAddr| match ip {
            IpAddr::V4(v) => (v.to_bits() as u128) << 96,
            IpAddr::V6(v) => v.to_bits(),
        };
        ip.is_loopback() || self.0.iter().any(|(net, n)| net.is_ipv4() == ip.is_ipv4() && (*n == 0 || (bits(*net) ^ bits(ip)) >> (128 - *n as u32) == 0))
    }

    /// Who is asking. Behind a proxy every connection comes from the proxy, which adds the real address as the last entry of
    /// X-Forwarded-For. From anyone else that header is worth nothing, because everyone can write it.
    pub fn client(&self, peer: SocketAddr, headers: &axum::http::HeaderMap) -> IpAddr {
        let ip = peer.ip().to_canonical();
        let forwarded = headers.get_all("x-forwarded-for").iter().next_back().and_then(|v| v.to_str().ok()).and_then(|v| v.rsplit(',').next());
        let Some(real) = forwarded.and_then(|v| v.trim().parse::<IpAddr>().ok()) else { return ip };
        if self.has(ip) {
            return real.to_canonical();
        }
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!("{ip} says that it asks for someone else (X-Forwarded-For), but pintu doesn't know it as a proxy, so everyone behind it counts as one. If it is yours, name it with --proxy or PINTU_PROXY"));
        ip
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_after_the_maximum_and_forgets_after_the_window() {
        let l = Limiter::new(2, Duration::from_millis(40));
        assert!(l.hit("a") && l.hit("a") && !l.hit("a"));
        assert_eq!((l.count("a"), l.count("b")), (3, 0));
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(l.count("a"), 0);
        assert!(l.hit("a") && l.hit("a"));
        l.undo("a");
        assert!(l.hit("a") && !l.hit("a"));
    }

    #[test]
    fn forwarded_addresses_only_count_from_a_known_proxy() {
        let mut h = axum::http::HeaderMap::new();
        h.insert("x-forwarded-for", "1.1.1.1, 9.9.9.9".parse().unwrap());
        let who = |p: &str, peer: &str| p.parse::<Proxies>().unwrap().client(peer.parse().unwrap(), &h).to_string();
        assert_eq!(who("", "127.0.0.1:1"), "9.9.9.9");
        assert_eq!(who("", "[::1]:1"), "9.9.9.9");
        assert_eq!(who("", "10.0.0.5:1"), "10.0.0.5");
        assert_eq!(who("10.0.0.5, fd00::/8", "10.0.0.5:1"), "9.9.9.9");
        assert_eq!(who("10.0.0.5, fd00::/8", "10.0.0.6:1"), "10.0.0.6");
        assert_eq!(who("10.0.0.5, fd00::/8", "[fd12::1]:1"), "9.9.9.9");
        assert_eq!(who("172.16.0.0/12", "172.31.2.3:1"), "9.9.9.9");
        assert_eq!(who("172.16.0.0/12", "172.32.2.3:1"), "172.32.2.3");
        assert_eq!(who("172.16.0.0/12", "[::ffff:172.18.0.2]:1"), "9.9.9.9");
        for bad in ["caddy", "10.0.0.0/33", "10.0.0/8", "::/129"] {
            assert!(bad.parse::<Proxies>().is_err(), "{bad}");
        }
    }

    #[test]
    fn one_home_counts_as_one() {
        assert_eq!(household("2001:db8:1:2:3:4:5:6"), household("2001:db8:1:2:ffff::1"));
        assert_ne!(household("2001:db8:1:2::1"), household("2001:db8:1:3::1"));
        assert_eq!(household("10.0.0.5"), "10.0.0.5");
    }
}
