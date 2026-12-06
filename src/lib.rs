#![deny(clippy::all)]

use std::{
  ffi::{OsStr, OsString},
  sync::{Mutex, OnceLock},
  thread,
  time::{Duration, Instant},
};

use napi::{bindgen_prelude::Result, Error};
use napi_derive::napi;
use sysinfo::{
  CpuRefreshKind, Disks, InterfaceOperationalState, MemoryRefreshKind, Networks, RefreshKind,
  System, MINIMUM_CPU_UPDATE_INTERVAL,
};

#[napi(object)]
pub struct MemoryUsage {
  pub total: f64,
  pub free: f64,
  pub used: f64,
  pub active: f64,
  pub available: f64,
  pub buffcache: f64,
  pub buffers: f64,
  pub cached: f64,
  pub slab: f64,
  pub reclaimable: f64,
  pub swaptotal: f64,
  pub swapused: f64,
  pub swapfree: f64,
  pub writeback: Option<f64>,
  pub dirty: Option<f64>,
}

#[napi(object)]
pub struct NetworkUsage {
  pub iface: String,
  pub operstate: String,
  pub rx_bytes: f64,
  pub rx_dropped: f64,
  pub rx_errors: f64,
  pub tx_bytes: f64,
  pub tx_dropped: f64,
  pub tx_errors: f64,
  pub rx_sec: f64,
  pub tx_sec: f64,
  pub ms: f64,
}

#[napi(object)]
pub struct FileSystemUsage {
  pub r_io: f64,
  pub w_io: f64,
  pub t_io: f64,
  pub r_io_sec: Option<f64>,
  pub w_io_sec: Option<f64>,
  pub t_io_sec: Option<f64>,
  pub r_wait_time: f64,
  pub w_wait_time: f64,
  pub t_wait_time: f64,
  pub r_wait_percent: Option<f64>,
  pub w_wait_percent: Option<f64>,
  pub t_wait_percent: Option<f64>,
  pub ms: f64,
}

struct SamplerState {
  system: System,
  networks: Networks,
  disks: Disks,
  last_cpu_refresh: Instant,
  /// CPU usage measured at `last_cpu_refresh`, reused when called again too soon.
  last_cpu_usage: Option<f64>,
  last_network_refresh: Instant,
  last_disk_refresh: Instant,
}

impl SamplerState {
  fn new() -> std::result::Result<Self, sysinfo::Error> {
    // Only CPU usage and memory are read from `System`. `System::new_all()` would also load
    // every process, which takes hundreds of milliseconds.
    let system = System::new_with_specifics(
      RefreshKind::nothing()
        .with_cpu(CpuRefreshKind::nothing().with_usage())
        .with_memory(MemoryRefreshKind::everything()),
    )?;

    Ok(Self {
      system,
      networks: Networks::new_with_refreshed_list()?,
      disks: Disks::new_with_refreshed_list()?,
      last_cpu_refresh: Instant::now(),
      last_cpu_usage: None,
      last_network_refresh: Instant::now(),
      last_disk_refresh: Instant::now(),
    })
  }
}

#[derive(Default)]
struct ProcMemInfo {
  active: u64,
  buffers: u64,
  cached: u64,
  slab: u64,
  reclaimable: u64,
  dirty: Option<u64>,
  writeback: Option<u64>,
}

fn sampler_state() -> &'static std::result::Result<Mutex<SamplerState>, String> {
  static STATE: OnceLock<std::result::Result<Mutex<SamplerState>, String>> = OnceLock::new();
  STATE.get_or_init(|| {
    SamplerState::new()
      .map(Mutex::new)
      .map_err(|err| format!("failed to initialize system information sampler: {err}"))
  })
}

fn to_number(value: u64) -> f64 {
  value as f64
}

fn elapsed_millis(elapsed: Duration) -> f64 {
  elapsed.as_secs_f64() * 1000.0
}

fn lock_state() -> Result<std::sync::MutexGuard<'static, SamplerState>> {
  sampler_state()
    .as_ref()
    .map_err(|err| Error::from_reason(err.clone()))?
    .lock()
    .map_err(|_| Error::from_reason("sampler state is poisoned".to_owned()))
}

fn find_network_data<'a>(
  networks: &'a Networks,
  iface: &str,
) -> Option<(&'a OsString, &'a sysinfo::NetworkData)> {
  networks.get_key_value(OsStr::new(iface)).or_else(|| {
    networks
      .iter()
      .find(|(name, _)| name.eq_ignore_ascii_case(iface))
  })
}

fn fallback_default_interface(networks: &Networks) -> Option<String> {
  networks
    .iter()
    .filter(|(name, _)| {
      let lowered = name.to_string_lossy().to_ascii_lowercase();
      !lowered.starts_with("lo") && !lowered.contains("loopback")
    })
    .max_by_key(|(_, data)| data.total_received() + data.total_transmitted())
    .map(|(name, _)| name.to_string_lossy().into_owned())
    .or_else(|| {
      networks
        .iter()
        .next()
        .map(|(name, _)| name.to_string_lossy().into_owned())
    })
}

/// Names under which an interface may appear in `sysinfo`.
///
/// On Windows `netdev` reports the adapter GUID as `name`, while `sysinfo` uses the
/// human-readable alias (e.g. `Ethernet`), which `netdev` exposes as `friendly_name`.
fn interface_names(interface: &netdev::Interface) -> impl Iterator<Item = &str> {
  std::iter::once(interface.name.as_str()).chain(interface.friendly_name.as_deref())
}

fn resolve_default_interface(networks: &Networks) -> Option<String> {
  netdev::get_default_interface()
    .ok()
    .and_then(|iface| {
      interface_names(&iface)
        .find_map(|candidate| find_network_data(networks, candidate))
        .map(|(name, _)| name.to_string_lossy().into_owned())
    })
    .or_else(|| fallback_default_interface(networks))
}

/// Maps the operational state to the strings used by Linux's `/sys/class/net/*/operstate`.
fn operstate_name(state: InterfaceOperationalState) -> &'static str {
  match state {
    InterfaceOperationalState::Up => "up",
    InterfaceOperationalState::Down => "down",
    InterfaceOperationalState::Testing => "testing",
    InterfaceOperationalState::Dormant => "dormant",
    InterfaceOperationalState::NotPresent => "notpresent",
    InterfaceOperationalState::LowerLayerDown => "lowerlayerdown",
    _ => "unknown",
  }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn parse_proc_meminfo() -> Option<ProcMemInfo> {
  let content = fs::read_to_string("/proc/meminfo").ok()?;
  let mut values: HashMap<&str, u64> = HashMap::new();

  for line in content.lines() {
    let mut parts = line.split_whitespace();
    let key = parts.next()?.trim_end_matches(':');
    let raw_value = parts.next()?.parse::<u64>().ok()?;
    values.insert(key, raw_value.saturating_mul(1024));
  }

  let reclaimable = values
    .get("KReclaimable")
    .copied()
    .or_else(|| values.get("SReclaimable").copied())
    .unwrap_or(0);

  Some(ProcMemInfo {
    active: values.get("Active").copied().unwrap_or(0),
    buffers: values.get("Buffers").copied().unwrap_or(0),
    cached: values.get("Cached").copied().unwrap_or(0),
    slab: values.get("Slab").copied().unwrap_or(0),
    reclaimable,
    dirty: values.get("Dirty").copied(),
    writeback: values.get("Writeback").copied(),
  })
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn parse_proc_meminfo() -> Option<ProcMemInfo> {
  None
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
fn detect_cpu_flags() -> Vec<String> {
  let mut flags = Vec::new();

  if std::arch::is_x86_feature_detected!("mmx") {
    flags.push("mmx".to_owned());
  }
  if std::arch::is_x86_feature_detected!("sse") {
    flags.push("sse".to_owned());
  }
  if std::arch::is_x86_feature_detected!("sse2") {
    flags.push("sse2".to_owned());
  }
  if std::arch::is_x86_feature_detected!("sse3") {
    flags.push("sse3".to_owned());
  }
  if std::arch::is_x86_feature_detected!("ssse3") {
    flags.push("ssse3".to_owned());
  }
  if std::arch::is_x86_feature_detected!("sse4.1") {
    flags.push("sse4.1".to_owned());
  }
  if std::arch::is_x86_feature_detected!("sse4.2") {
    flags.push("sse4.2".to_owned());
  }
  if std::arch::is_x86_feature_detected!("sse4a") {
    flags.push("sse4a".to_owned());
  }
  if std::arch::is_x86_feature_detected!("avx") {
    flags.push("avx".to_owned());
  }
  if std::arch::is_x86_feature_detected!("avx2") {
    flags.push("avx2".to_owned());
  }
  if std::arch::is_x86_feature_detected!("f16c") {
    flags.push("f16c".to_owned());
  }
  if std::arch::is_x86_feature_detected!("fma") {
    flags.push("fma".to_owned());
  }
  if std::arch::is_x86_feature_detected!("aes") {
    flags.push("aes".to_owned());
  }
  if std::arch::is_x86_feature_detected!("pclmulqdq") {
    flags.push("pclmulqdq".to_owned());
  }
  if std::arch::is_x86_feature_detected!("rdrand") {
    flags.push("rdrand".to_owned());
  }
  if std::arch::is_x86_feature_detected!("rdseed") {
    flags.push("rdseed".to_owned());
  }
  if std::arch::is_x86_feature_detected!("tsc") {
    flags.push("tsc".to_owned());
  }
  if std::arch::is_x86_feature_detected!("sha") {
    flags.push("sha".to_owned());
  }
  if std::arch::is_x86_feature_detected!("adx") {
    flags.push("adx".to_owned());
  }
  if std::arch::is_x86_feature_detected!("rtm") {
    flags.push("rtm".to_owned());
  }
  if std::arch::is_x86_feature_detected!("movbe") {
    flags.push("movbe".to_owned());
  }
  if std::arch::is_x86_feature_detected!("xsave") {
    flags.push("xsave".to_owned());
  }
  if std::arch::is_x86_feature_detected!("xsaveopt") {
    flags.push("xsaveopt".to_owned());
  }
  if std::arch::is_x86_feature_detected!("xsaves") {
    flags.push("xsaves".to_owned());
  }
  if std::arch::is_x86_feature_detected!("xsavec") {
    flags.push("xsavec".to_owned());
  }
  if std::arch::is_x86_feature_detected!("cmpxchg16b") {
    flags.push("cmpxchg16b".to_owned());
  }
  if std::arch::is_x86_feature_detected!("popcnt") {
    flags.push("popcnt".to_owned());
  }
  if std::arch::is_x86_feature_detected!("abm") {
    flags.push("abm".to_owned());
  }
  if std::arch::is_x86_feature_detected!("lzcnt") {
    flags.push("lzcnt".to_owned());
  }
  if std::arch::is_x86_feature_detected!("bmi1") {
    flags.push("bmi1".to_owned());
  }
  if std::arch::is_x86_feature_detected!("bmi2") {
    flags.push("bmi2".to_owned());
  }
  if std::arch::is_x86_feature_detected!("tbm") {
    flags.push("tbm".to_owned());
  }
  if std::arch::is_x86_feature_detected!("ermsb") {
    flags.push("ermsb".to_owned());
  }
  if std::arch::is_x86_feature_detected!("fxsr") {
    flags.push("fxsr".to_owned());
  }
  if std::arch::is_x86_feature_detected!("avx512f") {
    flags.push("avx512f".to_owned());
  }
  if std::arch::is_x86_feature_detected!("avx512cd") {
    flags.push("avx512cd".to_owned());
  }
  if std::arch::is_x86_feature_detected!("avx512er") {
    flags.push("avx512er".to_owned());
  }
  if std::arch::is_x86_feature_detected!("avx512pf") {
    flags.push("avx512pf".to_owned());
  }
  if std::arch::is_x86_feature_detected!("avx512bw") {
    flags.push("avx512bw".to_owned());
  }
  if std::arch::is_x86_feature_detected!("avx512dq") {
    flags.push("avx512dq".to_owned());
  }
  if std::arch::is_x86_feature_detected!("avx512vl") {
    flags.push("avx512vl".to_owned());
  }
  if std::arch::is_x86_feature_detected!("avx512ifma") {
    flags.push("avx512ifma".to_owned());
  }
  if std::arch::is_x86_feature_detected!("avx512vbmi") {
    flags.push("avx512vbmi".to_owned());
  }
  if std::arch::is_x86_feature_detected!("avx512vpopcntdq") {
    flags.push("avx512vpopcntdq".to_owned());
  }
  if std::arch::is_x86_feature_detected!("avx512vbmi2") {
    flags.push("avx512vbmi2".to_owned());
  }
  if std::arch::is_x86_feature_detected!("gfni") {
    flags.push("gfni".to_owned());
  }
  if std::arch::is_x86_feature_detected!("vaes") {
    flags.push("vaes".to_owned());
  }
  if std::arch::is_x86_feature_detected!("vpclmulqdq") {
    flags.push("vpclmulqdq".to_owned());
  }

  flags
}

#[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
fn detect_cpu_flags() -> Vec<String> {
  Vec::new()
}

#[napi(js_name = "getCpuUsage")]
pub async fn get_cpu_usage() -> Result<f64> {
  let mut state = lock_state()?;
  let elapsed = state.last_cpu_refresh.elapsed();

  // CPU usage is measured as the difference between two snapshots of the OS's
  // cumulative CPU time counters, which are only accurate when the snapshots are at
  // least `MINIMUM_CPU_UPDATE_INTERVAL` apart. When called again too soon, return the
  // last measurement instead of waiting, as `systeminformation` does. Only the first
  // measurement has no previous value and has to wait.
  if elapsed < MINIMUM_CPU_UPDATE_INTERVAL {
    if let Some(usage) = state.last_cpu_usage {
      return Ok(usage);
    }
    thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL - elapsed);
  }

  state.system.refresh_cpu_usage();
  state.last_cpu_refresh = Instant::now();

  let usage = state.system.global_cpu_usage() as f64;
  state.last_cpu_usage = Some(usage);
  Ok(usage)
}

#[napi(js_name = "getCpuFlags")]
pub async fn get_cpu_flags() -> Result<Vec<String>> {
  Ok(detect_cpu_flags())
}

#[napi(js_name = "getMemoryUsage")]
pub async fn get_memory_usage() -> Result<MemoryUsage> {
  let mut state = lock_state()?;
  state.system.refresh_memory();

  let total = state.system.total_memory();
  let free = state.system.free_memory();
  let used = state.system.used_memory();
  let available = state.system.available_memory();
  let total_swap = state.system.total_swap();
  let used_swap = state.system.used_swap();
  let free_swap = state.system.free_swap();

  let proc_mem = parse_proc_meminfo().unwrap_or_default();
  let active = if proc_mem.active > 0 {
    proc_mem.active
  } else {
    used
  };
  let buffers = proc_mem.buffers;
  let cached = proc_mem.cached;
  let slab = proc_mem.slab;
  let reclaimable = proc_mem.reclaimable;
  let buffcache = buffers.saturating_add(cached).saturating_add(slab);

  Ok(MemoryUsage {
    total: to_number(total),
    free: to_number(free),
    used: to_number(used),
    active: to_number(active),
    available: to_number(available),
    buffcache: to_number(buffcache),
    buffers: to_number(buffers),
    cached: to_number(cached),
    slab: to_number(slab),
    reclaimable: to_number(reclaimable),
    swaptotal: to_number(total_swap),
    swapused: to_number(used_swap),
    swapfree: to_number(free_swap),
    writeback: proc_mem.writeback.map(to_number),
    dirty: proc_mem.dirty.map(to_number),
  })
}

#[napi(js_name = "getDefaultNetworkId")]
pub async fn get_default_network_id() -> Result<String> {
  let state = lock_state()?;
  resolve_default_interface(&state.networks)
    .ok_or_else(|| Error::from_reason("no active network interface found".to_owned()))
}

#[napi(js_name = "getNetworkUsage")]
pub async fn get_network_usage(id: String) -> Result<NetworkUsage> {
  let mut state = lock_state()?;
  let elapsed = state.last_network_refresh.elapsed();
  state.networks.refresh(true);
  state.last_network_refresh = Instant::now();

  let (iface, data) = find_network_data(&state.networks, &id)
    .ok_or_else(|| Error::from_reason(format!("network interface not found: {id}")))?;
  let iface = iface.to_string_lossy();

  let elapsed_ms = elapsed_millis(elapsed).max(1.0);
  let rx_sec = to_number(data.received()) * 1000.0 / elapsed_ms;
  let tx_sec = to_number(data.transmitted()) * 1000.0 / elapsed_ms;

  Ok(NetworkUsage {
    iface: iface.clone().into_owned(),
    operstate: operstate_name(data.operational_state()).to_owned(),
    rx_bytes: to_number(data.total_received()),
    rx_dropped: 0.0,
    rx_errors: to_number(data.total_errors_on_received()),
    tx_bytes: to_number(data.total_transmitted()),
    tx_dropped: 0.0,
    tx_errors: to_number(data.total_errors_on_transmitted()),
    rx_sec,
    tx_sec,
    ms: elapsed_ms,
  })
}

#[napi(js_name = "getFileSystemUsage")]
pub async fn get_file_system_usage() -> Result<FileSystemUsage> {
  let mut state = lock_state()?;
  let elapsed = state.last_disk_refresh.elapsed();
  state.disks.refresh(true);
  state.last_disk_refresh = Instant::now();

  let mut total_read = 0_u64;
  let mut total_written = 0_u64;
  let mut delta_read = 0_u64;
  let mut delta_written = 0_u64;

  for disk in state.disks.iter() {
    let usage = disk.usage();
    total_read = total_read.saturating_add(usage.total_read_bytes);
    total_written = total_written.saturating_add(usage.total_written_bytes);
    delta_read = delta_read.saturating_add(usage.read_bytes);
    delta_written = delta_written.saturating_add(usage.written_bytes);
  }

  let elapsed_ms = elapsed_millis(elapsed).max(1.0);
  let r_io_sec = to_number(delta_read) * 1000.0 / elapsed_ms;
  let w_io_sec = to_number(delta_written) * 1000.0 / elapsed_ms;

  Ok(FileSystemUsage {
    r_io: to_number(total_read),
    w_io: to_number(total_written),
    t_io: to_number(total_read.saturating_add(total_written)),
    r_io_sec: Some(r_io_sec),
    w_io_sec: Some(w_io_sec),
    t_io_sec: Some(r_io_sec + w_io_sec),
    r_wait_time: 0.0,
    w_wait_time: 0.0,
    t_wait_time: 0.0,
    r_wait_percent: None,
    w_wait_percent: None,
    t_wait_percent: None,
    ms: elapsed_ms,
  })
}
