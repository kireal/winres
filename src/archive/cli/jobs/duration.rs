//! Count disjoint lookbacks, ending at the last closed minute. A single
//! successful stretch cannot masquerade as hundreds of independent trials.
use serde::Serialize;

#[derive(Clone, Copy, Default, Serialize)]
pub(super) struct Evidence {
    pub matched: usize,
    pub failed: usize,
    pub unknown: usize,
    pub full_windows: usize,
    pub matched_pct: Option<f64>,
    pub longest_fit_minutes: usize,
    pub measured_minutes: usize,
}

impl Evidence {
    pub fn count(history: &[Option<bool>], duration: usize) -> Self {
        let mut result = Self::default();
        let mut run = 0;
        for &minute in history {
            result.measured_minutes += usize::from(minute.is_some());
            run = if minute == Some(true) { run + 1 } else { 0 };
            result.longest_fit_minutes = result.longest_fit_minutes.max(run);
        }
        for window in history.rchunks_exact(duration) {
            result.full_windows += 1;
            if window.contains(&Some(false)) {
                result.failed += 1;
            } else if window.contains(&None) {
                result.unknown += 1;
            } else {
                result.matched += 1;
            }
        }
        if result.full_windows > 0 {
            result.matched_pct = Some(100. * result.matched as f64 / result.full_windows as f64);
        }
        result
    }

    pub fn verdict(&self) -> &'static str {
        if self.matched + self.failed < 3 {
            "insufficient_history"
        } else if self.matched * 5 < (self.matched + self.failed) * 4 {
            "low_fit"
        } else if self.matched * 5 < (self.matched + self.failed + self.unknown) * 4 {
            "insufficient_coverage"
        } else {
            "match"
        }
    }

    // Wilson lower score for ordering only, conservatively including gaps
    // in the denominator. Measurements can be correlated; never present
    // this score as an estimated probability or statistical guarantee.
    pub fn rank(&self) -> f64 {
        let n = (self.matched + self.failed + self.unknown) as f64;
        if n == 0. {
            return 0.;
        }
        let z = 1.96;
        let p = self.matched as f64 / n;
        (n * p + z * z / 2. - z * (n * p * (1. - p) + z * z / 4.).sqrt()) / (n + z * z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn count_distinguishes_gaps_from_failures_and_discards_partial_windows() {
        let (y, n, g) = (Some(true), Some(false), None);
        let e = Evidence::count(&[n, y, y, y, g, n, g, y, y], 2);
        assert_eq!((e.matched, e.failed, e.unknown), (2, 1, 1));
        assert_eq!((e.full_windows, e.matched_pct), (4, Some(50.)));
        assert!(Evidence::count(&[y; 8], 9).matched_pct.is_none());
        assert_eq!(e.longest_fit_minutes, 3);
        assert_eq!(e.verdict(), "low_fit");
        assert_eq!(
            Evidence::count(&[y; 3599], 1200).verdict(),
            "insufficient_history"
        );
        assert_eq!(Evidence::count(&[y; 3600], 1200).verdict(), "match");
        assert_eq!(
            Evidence::count(&[g, g, y, y, y], 1).verdict(),
            "insufficient_coverage"
        );
        assert!(
            Evidence::count(&[y; 3], 1).rank()
                < Evidence {
                    matched: 30,
                    failed: 1,
                    ..Default::default()
                }
                .rank()
        );
    }
}
