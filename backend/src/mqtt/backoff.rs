//! Délai de reconnexion exponentiel avec gigue.

use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Backoff {
    min: Duration,
    max: Duration,
    attempt: u32,
}

impl Backoff {
    pub fn new(min: Duration, max: Duration) -> Self {
        let min = min.max(Duration::from_millis(100));
        Self {
            min,
            max: max.max(min),
            attempt: 0,
        }
    }

    /// Délai avant la prochaine tentative : `min × 2^n`, plafonné à `max`,
    /// avec une gigue de ±20 % pour éviter les reconnexions synchronisées.
    pub fn next_delay(&mut self) -> Duration {
        let factor = 2u32.saturating_pow(self.attempt.min(16));
        let base = self.min.saturating_mul(factor).min(self.max);
        self.attempt = self.attempt.saturating_add(1);
        let jitter_permille = 800 + (crate::crypto::random_u32() % 401) as u64; // 0.8 à 1.2
        let millis = (base.as_millis() as u64).saturating_mul(jitter_permille) / 1000;
        Duration::from_millis(millis).min(self.max.mul_f64(1.2))
    }

    pub fn reset(&mut self) {
        self.attempt = 0;
    }

    pub fn attempts(&self) -> u32 {
        self.attempt
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grows_exponentially_and_is_capped() {
        let mut b = Backoff::new(Duration::from_secs(1), Duration::from_secs(30));
        let delays: Vec<Duration> = (0..10).map(|_| b.next_delay()).collect();
        assert!(delays[0] >= Duration::from_millis(800) && delays[0] <= Duration::from_millis(1200));
        assert!(delays[3] >= Duration::from_millis(6400) && delays[3] <= Duration::from_millis(9600));
        for d in &delays[6..] {
            assert!(*d <= Duration::from_secs(36), "plafond dépassé : {d:?}");
            assert!(*d >= Duration::from_secs(24));
        }
        assert_eq!(b.attempts(), 10);
    }

    #[test]
    fn reset_restarts_from_minimum() {
        let mut b = Backoff::new(Duration::from_secs(2), Duration::from_secs(60));
        for _ in 0..5 {
            b.next_delay();
        }
        b.reset();
        assert_eq!(b.attempts(), 0);
        assert!(b.next_delay() <= Duration::from_millis(2400));
    }

    #[test]
    fn max_never_below_min() {
        let mut b = Backoff::new(Duration::from_secs(10), Duration::from_secs(1));
        assert!(b.next_delay() >= Duration::from_secs(8));
    }
}
