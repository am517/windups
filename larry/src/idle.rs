//! "Is the device busy?" for background work (the full-hash pass). Cheap to ask: one
//! `getloadavg` call and, on Linux, a few small reads of `/sys/class/power_supply`.
//!
//! Where a signal is not available (load on non-Unix systems, battery state off Linux) it is
//! treated as "not busy" rather than blocking the work forever.
use serde::Deserialize;

/// Settings for what counts as idle (`[full_pass]`, shared with the pass).
#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct IdleCfg {
    /// One-minute load average per CPU above which the device is busy.
    pub max_load_per_cpu: f64,
    /// Do not run on battery power.
    pub skip_on_battery: bool,
}

impl Default for IdleCfg {
    fn default() -> Self {
        Self {
            max_load_per_cpu: 0.5,
            skip_on_battery: true,
        }
    }
}

/// One-minute load average divided by the number of CPUs, when the system reports it.
pub fn load_per_cpu() -> Option<f64> {
    #[cfg(unix)]
    {
        let mut l = [0f64; 1];
        // SAFETY: getloadavg writes at most `nelem` (1) doubles into the array.
        let n = unsafe { libc::getloadavg(l.as_mut_ptr(), 1) };
        let cpus = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
        (n >= 1).then(|| l[0] / cpus)
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// True when a battery is present and discharging (Linux; false elsewhere or when unknown).
pub fn on_battery() -> bool {
    let Ok(dir) = std::fs::read_dir("/sys/class/power_supply") else {
        return false;
    };
    dir.flatten().any(|e| {
        let p = e.path();
        std::fs::read_to_string(p.join("type")).is_ok_and(|t| t.trim() == "Battery")
            && std::fs::read_to_string(p.join("status")).is_ok_and(|s| s.trim() == "Discharging")
    })
}

/// Why the device is busy, or None when background work may run.
pub fn busy(cfg: &IdleCfg) -> Option<String> {
    if let Some(l) = load_per_cpu().filter(|l| *l > cfg.max_load_per_cpu) {
        return Some(format!(
            "busy: load {l:.2} per CPU (limit {:.2})",
            cfg.max_load_per_cpu
        ));
    }
    if cfg.skip_on_battery && on_battery() {
        return Some("on battery power".into());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zero_limit_is_busy_and_a_huge_one_is_not() {
        let strict = IdleCfg {
            max_load_per_cpu: -1.0,
            skip_on_battery: false,
        };
        let lax = IdleCfg {
            max_load_per_cpu: 1.0e9,
            skip_on_battery: false,
        };
        if load_per_cpu().is_some() {
            assert!(busy(&strict).unwrap().starts_with("busy: load"));
        }
        assert_eq!(busy(&lax), None);
    }
}
