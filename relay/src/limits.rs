use std::{
    collections::{HashMap, VecDeque},
    net::IpAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const BUCKET_CAPACITY: f64 = 60.0;
const BUCKET_REFILL: Duration = Duration::from_secs(10);

pub struct TokenBucket {
    tokens: f64,
    last: Instant,
}

impl TokenBucket {
    pub fn new() -> Self {
        Self {
            tokens: BUCKET_CAPACITY,
            last: Instant::now(),
        }
    }

    pub fn take(&mut self) -> bool {
        let now = Instant::now();
        let refill = now.duration_since(self.last).as_secs_f64() / BUCKET_REFILL.as_secs_f64();
        self.tokens = (self.tokens + refill * BUCKET_CAPACITY).min(BUCKET_CAPACITY);
        self.last = now;
        if self.tokens < 1.0 {
            return false;
        }
        self.tokens -= 1.0;
        true
    }
}

/// Sliding window of hits per key.
pub struct RateWindow {
    max: usize,
    period: Duration,
    hits: HashMap<String, VecDeque<Instant>>,
}

impl RateWindow {
    pub fn new(max: usize, period: Duration) -> Self {
        Self {
            max,
            period,
            hits: HashMap::new(),
        }
    }

    pub fn hit(&mut self, key: &str) -> bool {
        let now = Instant::now();
        let period = self.period;
        let fresh = |hits: &mut VecDeque<Instant>| {
            while hits
                .front()
                .is_some_and(|at| now.duration_since(*at) >= period)
            {
                hits.pop_front();
            }
        };
        if self.hits.len() > 1024 {
            self.hits.retain(|_, hits| {
                fresh(hits);
                !hits.is_empty()
            });
        }
        let hits = self.hits.entry(key.to_owned()).or_default();
        fresh(hits);
        if hits.len() >= self.max {
            return false;
        }
        hits.push_back(now);
        true
    }
}

pub struct IpLimiter {
    max: usize,
    counts: Mutex<HashMap<IpAddr, usize>>,
}

pub struct IpGuard {
    limiter: Arc<IpLimiter>,
    ip: IpAddr,
}

impl IpLimiter {
    pub fn new(max: usize) -> Arc<Self> {
        Arc::new(Self {
            max,
            counts: Mutex::new(HashMap::new()),
        })
    }

    pub fn acquire(self: &Arc<Self>, ip: IpAddr) -> Option<IpGuard> {
        let mut counts = self.counts.lock().expect("ip limiter lock");
        let count = counts.entry(ip).or_default();
        if *count >= self.max {
            return None;
        }
        *count += 1;
        Some(IpGuard {
            limiter: Arc::clone(self),
            ip,
        })
    }
}

impl Drop for IpGuard {
    fn drop(&mut self) {
        let mut counts = self.limiter.counts.lock().expect("ip limiter lock");
        if let Some(count) = counts.get_mut(&self.ip) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&self.ip);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_allows_sixty_then_refuses() {
        let mut bucket = TokenBucket::new();
        assert!((0..60).all(|_| bucket.take()));
        assert!(!bucket.take());
    }

    #[test]
    fn window_caps_per_key() {
        let mut window = RateWindow::new(30, Duration::from_secs(60));
        assert!((0..30).all(|_| window.hit("a")));
        assert!(!window.hit("a"));
        assert!(window.hit("b"));
    }

    #[test]
    fn ip_guards_release_on_drop() {
        let limiter = IpLimiter::new(2);
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        let first = limiter.acquire(ip).unwrap();
        let _second = limiter.acquire(ip).unwrap();
        assert!(limiter.acquire(ip).is_none());
        drop(first);
        assert!(limiter.acquire(ip).is_some());
    }
}
