//! Spending limits for Claude (F4-M2): a per-request limit, a monthly
//! limit, the chosen model, and what this month has cost so far. Kept in
//! `metadata/ai-budget.json`. Rust sends the per-request limit and what is
//! left of the month with each Claude request; the API refuses a request
//! whose worst case (counted tokens, every output token) is over either,
//! before anything is sent, and reports the real cost, recorded here.

use super::{LocalStorageBackend, StorageError};

pub const MODELS: &[&str] = &["claude-sonnet-5-5", "claude-opus-5-5"];
const DEFAULT_PER_REQUEST: f64 = 0.50;
const DEFAULT_MONTHLY: f64 = 10.0;

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AiBudget {
    pub per_request_usd: f64,
    pub monthly_usd: f64,
    pub model: String,
    /// "YYYY-MM" (UTC) of `spent_usd`.
    pub month: String,
    pub spent_usd: f64,
}

impl Default for AiBudget {
    fn default() -> Self {
        Self {
            per_request_usd: DEFAULT_PER_REQUEST,
            monthly_usd: DEFAULT_MONTHLY,
            model: MODELS[0].to_string(),
            month: current_month(),
            spent_usd: 0.0,
        }
    }
}

impl AiBudget {
    pub fn remaining_usd(&self) -> f64 {
        (self.monthly_usd - self.spent_usd).max(0.0)
    }
}

/// The current month, UTC, as "YYYY-MM".
pub fn current_month() -> String {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() / 86_400)
        .unwrap_or(0) as i64;
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}")
}

fn limit_ok(value: f64, max: f64) -> bool {
    value.is_finite() && value > 0.0 && value <= max
}

impl LocalStorageBackend {
    fn ai_budget_file(&self) -> Result<std::path::PathBuf, StorageError> {
        Ok(self.ensure_vault_child("metadata")?.join("ai-budget.json"))
    }

    fn write_ai_budget(&self, budget: &AiBudget) -> Result<(), StorageError> {
        let path = self.ai_budget_file()?;
        let temporary = path.with_file_name(".ai-budget.json.tmp");
        let json = serde_json::to_vec_pretty(budget).map_err(|_| StorageError::io("Failed to save AI limits"))?;
        std::fs::write(&temporary, json).map_err(|_| StorageError::io("Failed to save AI limits"))?;
        if std::fs::rename(&temporary, &path).is_err() {
            let _ = std::fs::remove_file(&temporary);
            return Err(StorageError::io("Failed to save AI limits"));
        }
        Ok(())
    }

    /// The limits and this month's spending (a new month starts at zero).
    pub(super) fn ai_budget_inner(&self) -> Result<AiBudget, StorageError> {
        let path = self.ai_budget_file()?;
        let mut budget = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(_) => AiBudget::default(),
        };
        let month = current_month();
        if budget.month != month {
            budget.month = month;
            budget.spent_usd = 0.0;
        }
        if !MODELS.contains(&budget.model.as_str()) {
            budget.model = MODELS[0].to_string();
        }
        Ok(budget)
    }

    pub(super) fn set_ai_budget_inner(&self, per_request: f64, monthly: f64, model: &str) -> Result<(), StorageError> {
        if !limit_ok(per_request, 100.0) || !limit_ok(monthly, 10_000.0) {
            return Err(StorageError::invalid_path("Limits must be above $0 (at most $100 per request and $10,000 a month)"));
        }
        if per_request > monthly {
            return Err(StorageError::invalid_path("The per-request limit cannot be above the monthly limit"));
        }
        if !MODELS.contains(&model) {
            return Err(StorageError::invalid_path("That model is not available"));
        }
        let _primary = self.enter_primary()?;
        let mut budget = self.ai_budget_inner()?;
        budget.per_request_usd = per_request;
        budget.monthly_usd = monthly;
        budget.model = model.to_string();
        self.write_ai_budget(&budget)
    }

    pub(super) fn record_ai_spend_inner(&self, cost: f64) -> Result<(), StorageError> {
        if !cost.is_finite() || !(0.0..=100.0).contains(&cost) {
            return Err(StorageError::invalid_path("Cost is invalid"));
        }
        let _primary = self.enter_primary()?;
        let mut budget = self.ai_budget_inner()?;
        budget.spent_usd += cost;
        self.write_ai_budget(&budget)
    }

    #[cfg(test)]
    pub(crate) fn set_ai_budget_month_for_test(&self, month: &str) {
        let mut budget = self.ai_budget_inner().unwrap();
        budget.month = month.to_string();
        self.write_ai_budget(&budget).unwrap();
    }
}
