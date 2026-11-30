//! Server-owned admission policy. Clients may request less work, never raise limits.
use super::types::{JobParameters, Snapshot};
use serde::Serialize;
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Policy {
    pub mode: String,
    pub max_active_per_user: i64,
    pub max_pending_per_user: i64,
    pub max_pending: i64,
    pub max_runtime_seconds: u64,
    pub max_snapshot_bytes: usize,
    pub max_result_bytes: usize,
    pub max_storage_bytes: i64,
    pub max_storage_per_user_bytes: i64,
    pub retention_days: i64,
    pub queue_ttl_seconds: i64,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            mode: "local".into(),
            max_active_per_user: 1,
            max_pending_per_user: 4,
            max_pending: 32,
            max_runtime_seconds: 3600,
            max_snapshot_bytes: 64 * 1024 * 1024,
            max_result_bytes: 32 * 1024 * 1024,
            max_storage_bytes: 512 * 1024 * 1024,
            max_storage_per_user_bytes: 256 * 1024 * 1024,
            retention_days: 30,
            queue_ttl_seconds: 86400,
        }
    }
}
impl Policy {
    pub fn from_env() -> Result<Self, String> {
        let mut p = Self::default();
        p.mode = std::env::var("AIR_EDA_ANALYSIS_MODE").unwrap_or(p.mode);
        if !["local", "server", "disabled"].contains(&p.mode.as_str()) {
            return Err("AIR_EDA_ANALYSIS_MODE must be local, server or disabled".into());
        }
        macro_rules! setting {
            ($field:ident, $name:literal, $min:expr, $max:expr) => {
                if let Ok(raw) = std::env::var($name) {
                    let value = raw.parse().map_err(|_| format!("invalid {}", $name))?;
                    if !($min..=$max).contains(&value) {
                        return Err(format!("{} outside {}..{}", $name, $min, $max));
                    }
                    p.$field = value;
                }
            };
        }
        setting!(max_active_per_user, "AIR_EDA_ANALYSIS_USER_ACTIVE", 1, 8);
        setting!(max_pending_per_user, "AIR_EDA_ANALYSIS_USER_PENDING", 1, 32);
        setting!(
            max_runtime_seconds,
            "AIR_EDA_ANALYSIS_MAX_SECONDS",
            300,
            43260
        );
        setting!(
            max_storage_bytes,
            "AIR_EDA_ANALYSIS_STORAGE_BYTES",
            64 * 1024 * 1024,
            100_i64 * 1024 * 1024 * 1024
        );
        setting!(
            max_storage_per_user_bytes,
            "AIR_EDA_ANALYSIS_USER_STORAGE_BYTES",
            64 * 1024 * 1024,
            100_i64 * 1024 * 1024 * 1024
        );
        setting!(retention_days, "AIR_EDA_ANALYSIS_RETENTION_DAYS", 1, 3650);
        Ok(p)
    }
    pub fn timeout(&self, s: &Snapshot) -> Result<u64, String> {
        let seconds = match &s.parameters {
            JobParameters::Emc(p) => {
                u64::from(
                    p.mesh_convergence
                        .as_ref()
                        .map(|m| m.time_budget_seconds)
                        .unwrap_or(1800),
                ) + 60
            }
            _ => 300,
        };
        if seconds > self.max_runtime_seconds {
            return Err(format!(
                "計算時間が上限 {} 秒を超えています（EMCの終了処理60秒を含みます）。",
                self.max_runtime_seconds
            ));
        }
        Ok(seconds)
    }
}
pub const BUILD: &str = env!("AIR_EDA_ANALYSIS_BUILD");
pub fn capabilities() -> serde_json::Value {
    serde_json::json!({"protocol":1,"build":BUILD,"extensions":super::types::manifests()})
}
