use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default)]
pub struct HostSnapshot {
    pub cpu_usage_pct: f32,
    pub cpu_cores: u16,
    pub load_avg_1m: f32,
    pub ram_used_bytes: u64,
    pub ram_total_bytes: u64,
    pub swap_used_bytes: u64,
    pub swap_total_bytes: u64,
    pub disk_used_bytes: u64,
    pub disk_total_bytes: u64,
    pub net_rx_kbps: u64,
    pub net_tx_kbps: u64,
}

/// Zero-dependency host resource monitor for Linux VPS (`/proc/stat`, `/proc/meminfo`,
/// `/proc/loadavg`, `/proc/net/dev`, and periodic `df -B1 /`).
pub struct HostMonitor {
    #[cfg(target_os = "linux")]
    prev_cpu: Option<(u64, u64)>,
    #[cfg(target_os = "linux")]
    prev_net: Option<(u64, u64)>,
    #[cfg(target_os = "linux")]
    last_disk_check: Option<Instant>,
    #[cfg(target_os = "linux")]
    cached_disk: (u64, u64),
    #[cfg(not(target_os = "linux"))]
    _unused: Option<Instant>,
}

impl Default for HostMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl HostMonitor {
    pub fn new() -> Self {
        Self {
            #[cfg(target_os = "linux")]
            prev_cpu: read_proc_cpu_totals(),
            #[cfg(target_os = "linux")]
            prev_net: read_proc_net_totals(),
            #[cfg(target_os = "linux")]
            last_disk_check: None,
            #[cfg(target_os = "linux")]
            cached_disk: (0, 0),
            #[cfg(not(target_os = "linux"))]
            _unused: None,
        }
    }

    pub fn sample(&mut self, window_secs: f64) -> HostSnapshot {
        #[cfg(target_os = "linux")]
        {
            let secs = window_secs.max(0.2);

            // 1. CPU % from /proc/stat delta
            let cur_cpu = read_proc_cpu_totals();
            let cpu_usage_pct = match (self.prev_cpu, cur_cpu) {
                (Some((p_tot, p_idle)), Some((c_tot, c_idle))) => {
                    let dt = c_tot.saturating_sub(p_tot);
                    let di = c_idle.saturating_sub(p_idle);
                    if dt > 0 {
                        (((dt.saturating_sub(di)) as f64 / dt as f64) * 100.0)
                            .clamp(0.0, 100.0) as f32
                    } else {
                        0.0
                    }
                }
                _ => 0.0,
            };
            self.prev_cpu = cur_cpu;

            // 2. Network RX/TX kbps from /proc/net/dev delta (all non-loopback NICs)
            let cur_net = read_proc_net_totals();
            let (net_rx_kbps, net_tx_kbps) = match (self.prev_net, cur_net) {
                (Some((p_rx, p_tx)), Some((c_rx, c_tx))) => {
                    let drx = c_rx.saturating_sub(p_rx);
                    let dtx = c_tx.saturating_sub(p_tx);
                    (
                        ((drx as f64 * 8.0) / 1000.0 / secs) as u64,
                        ((dtx as f64 * 8.0) / 1000.0 / secs) as u64,
                    )
                }
                _ => (0, 0),
            };
            self.prev_net = cur_net;

            // 3. RAM & Swap from /proc/meminfo
            let (ram_used_bytes, ram_total_bytes, swap_used_bytes, swap_total_bytes) =
                read_proc_meminfo();

            // 4. Load average & core count
            let load_avg_1m = read_proc_loadavg();
            let cpu_cores = std::thread::available_parallelism()
                .map(|n| n.get() as u16)
                .unwrap_or(1);

            // 5. Disk usage (cached for 10s so we don't spawn df every 2s)
            let need_disk = self
                .last_disk_check
                .map_or(true, |t| t.elapsed() >= Duration::from_secs(10));
            if need_disk {
                self.last_disk_check = Some(Instant::now());
                if let Some((used, total)) = read_root_disk_bytes() {
                    self.cached_disk = (used, total);
                }
            }

            HostSnapshot {
                cpu_usage_pct,
                cpu_cores,
                load_avg_1m,
                ram_used_bytes,
                ram_total_bytes,
                swap_used_bytes,
                swap_total_bytes,
                disk_used_bytes: self.cached_disk.0,
                disk_total_bytes: self.cached_disk.1,
                net_rx_kbps,
                net_tx_kbps,
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (window_secs, Duration::from_secs(1));
            HostSnapshot {
                cpu_cores: std::thread::available_parallelism()
                    .map(|n| n.get() as u16)
                    .unwrap_or(1),
                ..Default::default()
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn read_proc_cpu_totals() -> Option<(u64, u64)> {
    let text = std::fs::read_to_string("/proc/stat").ok()?;
    let line = text.lines().next()?;
    let mut parts = line.split_whitespace();
    if parts.next()? != "cpu" {
        return None;
    }
    let vals: Vec<u64> = parts.filter_map(|p| p.parse::<u64>().ok()).collect();
    if vals.len() < 4 {
        return None;
    }
    let total: u64 = vals.iter().sum();
    let idle = vals[3] + vals.get(4).copied().unwrap_or(0); // idle + iowait
    Some((total, idle))
}

#[cfg(target_os = "linux")]
fn read_proc_meminfo() -> (u64, u64, u64, u64) {
    let Ok(text) = std::fs::read_to_string("/proc/meminfo") else {
        return (0, 0, 0, 0);
    };
    let mut mem_total = 0u64;
    let mut mem_avail = 0u64;
    let mut swap_total = 0u64;
    let mut swap_free = 0u64;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else { continue };
        let val_kb = parts
            .next()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        match key {
            "MemTotal:" => mem_total = val_kb * 1024,
            "MemAvailable:" => mem_avail = val_kb * 1024,
            "SwapTotal:" => swap_total = val_kb * 1024,
            "SwapFree:" => swap_free = val_kb * 1024,
            _ => {}
        }
    }
    let ram_used = mem_total.saturating_sub(mem_avail);
    let swap_used = swap_total.saturating_sub(swap_free);
    (ram_used, mem_total, swap_used, swap_total)
}

#[cfg(target_os = "linux")]
fn read_proc_loadavg() -> f32 {
    std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|t| t.split_whitespace().next()?.parse::<f32>().ok())
        .unwrap_or(0.0)
}

#[cfg(target_os = "linux")]
fn read_proc_net_totals() -> Option<(u64, u64)> {
    let text = std::fs::read_to_string("/proc/net/dev").ok()?;
    let mut rx_sum = 0u64;
    let mut tx_sum = 0u64;
    for line in text.lines().skip(2) {
        let Some((iface, rest)) = line.split_once(':') else {
            continue;
        };
        let iface = iface.trim();
        if iface == "lo" || iface.is_empty() {
            continue;
        }
        let cols: Vec<u64> = rest
            .split_whitespace()
            .filter_map(|p| p.parse::<u64>().ok())
            .collect();
        if cols.len() >= 9 {
            rx_sum = rx_sum.saturating_add(cols[0]);
            tx_sum = tx_sum.saturating_add(cols[8]);
        }
    }
    Some((rx_sum, tx_sum))
}

#[cfg(target_os = "linux")]
fn read_root_disk_bytes() -> Option<(u64, u64)> {
    let out = std::process::Command::new("df")
        .args(["-B1", "--output=used,size", "/"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().nth(1)?;
    let mut parts = line.split_whitespace();
    let used = parts.next()?.parse::<u64>().ok()?;
    let total = parts.next()?.parse::<u64>().ok()?;
    Some((used, total))
}
