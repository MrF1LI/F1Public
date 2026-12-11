//! A hard task budget with a small protected saving phase for annotation workflows.
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode", test))]
use anyhow::{Result, ensure};
use serde::Serialize;

#[derive(Clone, Debug, Default, Serialize)]
pub struct BudgetSnapshot {
    pub limit: u32,
    pub used: u32,
    pub remaining: u32,
    pub annotation_reserve: u32,
    pub investigation_used: u32,
    pub investigation_limit: u32,
    pub deferred_lookups: u32,
}
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode", test))]
pub(super) struct Budget {
    limit: u32,
    used: u32,
    investigation_used: u32,
    reserve: u32,
    deferred: u32,
}
#[cfg(any(feature = "ai-model-api", feature = "ai-opencode", test))]
impl Budget {
    pub fn new(limit: u32, annotations: bool) -> Self {
        Self {
            limit,
            used: 0,
            investigation_used: 0,
            reserve: if annotations { (limit / 4).min(6) } else { 0 },
            deferred: 0,
        }
    }
    pub fn check(&self) -> Result<()> {
        ensure!(
            self.used < self.limit,
            "AI tool-call limit reached ({}/{})",
            self.used,
            self.limit
        );
        // Denied lookups must not consume the saving reserve, but retries remain bounded.
        ensure!(
            self.deferred < self.limit.max(8),
            "AI deferred-lookup retry limit reached; stop repeating lookups and finish the task"
        );
        Ok(())
    }
    pub fn admit(&mut self, finalization: bool) -> Result<u32> {
        self.check()?;
        if self.reserve > 0 && !finalization && self.investigation_used >= self.limit - self.reserve
        {
            self.deferred += 1;
            anyhow::bail!(
                "Investigation budget reached. {} of {} calls remain for saving findings/annotations and coverage (annotate_code, list_annotations, save_vulnerability, record_scan_coverage). Save findings from already inspected code now; do not retry broad lookups. Unread code still requires a new task",
                self.limit - self.used,
                self.limit
            );
        }
        self.used += 1;
        if !finalization {
            self.investigation_used += 1;
        }
        Ok(self.used)
    }
    pub fn snapshot(&self) -> BudgetSnapshot {
        BudgetSnapshot {
            limit: self.limit,
            used: self.used,
            remaining: self.limit.saturating_sub(self.used),
            annotation_reserve: self.reserve,
            investigation_used: self.investigation_used,
            investigation_limit: self.limit - self.reserve,
            deferred_lookups: self.deferred,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saving_reserve_survives_a_parallel_batch_of_late_lookups_and_respects_the_hard_cap() {
        let mut b = Budget::new(24, true);
        for _ in 0..18 {
            b.admit(false).unwrap();
        }
        for _ in 0..7 {
            assert!(
                b.admit(false)
                    .unwrap_err()
                    .to_string()
                    .contains("annotate_code")
            );
        }
        assert_eq!(b.snapshot().remaining, 6);
        for _ in 0..6 {
            b.admit(true).unwrap();
        }
        assert!(
            b.admit(true)
                .unwrap_err()
                .to_string()
                .contains("limit reached")
        );
        assert_eq!(b.snapshot().used, 24);
    }
    #[test]
    fn deferred_probes_are_bounded_and_small_or_readonly_budgets_keep_their_limit() {
        let mut b = Budget::new(4, true);
        for _ in 0..3 {
            b.admit(false).unwrap();
        }
        for _ in 0..8 {
            assert!(b.admit(false).is_err());
        }
        assert!(b.check().is_err());
        for annotations in [true, false] {
            let mut b = Budget::new(1, annotations);
            b.admit(false).unwrap();
            assert!(b.admit(true).is_err());
        }
    }
}
