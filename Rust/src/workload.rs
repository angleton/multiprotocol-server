use crate::Telemetry;
use axum::http::{HeaderMap, StatusCode};
use serde::Serialize;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

const CPU_HEADER: &str = "x-workload-cpu-percent";
const DURATION_HEADER: &str = "x-workload-duration-ms";
pub(crate) const AFFINITY_HEADER: &str = "x-workload-affinity";
const MAX_CPU_PERCENT: u8 = 100;
/// Maximum duration of a simulated workload. Change this value to adjust the cap.
pub const MAX_WORKLOAD_DURATION: Duration = Duration::from_secs(10 * 60);
const SLICE: Duration = Duration::from_millis(50);

#[derive(Debug, thiserror::Error)]
pub enum WorkloadError {
    #[error("CPU percentage must be between 0 and 100, got {0}")]
    InvalidCpuPercent(u8),
    #[error("no available logical CPU could be selected for affinity")]
    NoAvailableCpu,
    #[error("enforced processor affinity is not supported on this platform")]
    AffinityUnsupported,
    #[error("failed to set processor affinity for logical CPU {0}")]
    AffinityFailed(usize),
    #[error("failed to start affinity worker: {0}")]
    WorkerStart(#[source] std::io::Error),
    #[error("failed to initialize affinity worker runtime: {0}")]
    WorkerRuntime(#[source] std::io::Error),
    #[error("affinity worker stopped unexpectedly")]
    WorkerStopped,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum RequestError {
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Workload(#[from] WorkloadError),
}

impl RequestError {
    pub(crate) fn http_status(&self) -> StatusCode {
        match self {
            Self::Invalid(_) => StatusCode::BAD_REQUEST,
            Self::Workload(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct WorkloadSnapshot {
    pub target_cpu_percent: u8,
    pub target_duration_ms: u64,
    pub observed_duration_ms: u64,
    pub observed_cpu_percent: f64,
    pub affinity_cpu: Option<usize>,
    #[cfg(all(test, target_os = "windows"))]
    #[serde(skip)]
    sampled_cpus: Vec<usize>,
}

#[derive(Clone, Copy)]
pub(crate) struct WorkloadRequest {
    cpu_percent: u8,
    duration: Duration,
    affinity: bool,
}

pub(crate) fn from_values(
    cpu: Option<&str>,
    duration: Option<&str>,
    affinity: Option<&str>,
) -> Result<Option<WorkloadRequest>, RequestError> {
    if cpu.is_none() && duration.is_none() && affinity.is_none() {
        return Ok(None);
    }
    let cpu_percent = cpu
        .and_then(|value| value.parse::<u8>().ok())
        .filter(|value| *value <= MAX_CPU_PERCENT)
        .ok_or_else(|| RequestError::Invalid("workload CPU percentage must be 0 to 100".into()))?;
    let duration_ms = duration
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or_else(|| RequestError::Invalid("workload duration must be milliseconds".into()))?;
    let affinity = match affinity {
        None | Some("false") => false,
        Some("true") => true,
        Some(_) => {
            return Err(RequestError::Invalid(
                "workload affinity must be true or false".into(),
            ))
        }
    };
    Ok(Some(WorkloadRequest {
        cpu_percent,
        duration: capped_duration(Duration::from_millis(duration_ms)),
        affinity,
    }))
}

fn capped_duration(duration: Duration) -> Duration {
    duration.min(MAX_WORKLOAD_DURATION)
}

fn busy_for_slice(
    slice_start: Duration,
    slice_end: Duration,
    busy: Duration,
    cpu_percent: u8,
) -> Duration {
    let target_busy = slice_end * u32::from(cpu_percent) / 100;
    target_busy
        .saturating_sub(busy)
        .min(slice_end.saturating_sub(slice_start))
}

pub(crate) fn from_headers(headers: &HeaderMap) -> Result<Option<WorkloadRequest>, RequestError> {
    let get = |name| {
        headers
            .get(name)
            .map(|value| {
                value
                    .to_str()
                    .map_err(|_| RequestError::Invalid(format!("invalid {name} header")))
            })
            .transpose()
    };
    from_values(
        get(CPU_HEADER)?,
        get(DURATION_HEADER)?,
        get(AFFINITY_HEADER)?,
    )
}

pub(crate) async fn run_from_headers(
    headers: &HeaderMap,
    telemetry: &Telemetry,
) -> Result<(), RequestError> {
    if let Some(request) = from_headers(headers)? {
        run(request, telemetry).await?;
    }
    Ok(())
}

pub(crate) async fn run(
    request: WorkloadRequest,
    telemetry: &Telemetry,
) -> Result<(), RequestError> {
    let snapshot =
        simulate_cpu_load(request.cpu_percent, request.duration, request.affinity).await?;
    telemetry.record_workload(snapshot);
    Ok(())
}

struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Simulate a percentage of one logical CPU for up to [`MAX_WORKLOAD_DURATION`].
///
/// With affinity enabled, a dedicated thread is pinned to one available logical
/// CPU. Without it, the operating system may move the work between CPUs.
/// The returned CPU percentage estimates busy wall time, not OS CPU time.
pub async fn simulate_cpu_load(
    cpu_percent: u8,
    duration: Duration,
    affinity: bool,
) -> Result<WorkloadSnapshot, WorkloadError> {
    if cpu_percent > MAX_CPU_PERCENT {
        return Err(WorkloadError::InvalidCpuPercent(cpu_percent));
    }
    let target = capped_duration(duration);
    if !affinity {
        return Ok(simulate(cpu_percent, target, None, None).await);
    }

    // macOS affinity tags are scheduling hints, not logical-CPU pinning.
    if cfg!(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "windows",
        target_os = "freebsd",
        target_os = "netbsd"
    ))) {
        return Err(WorkloadError::AffinityUnsupported);
    }

    let cancelled = Arc::new(AtomicBool::new(false));
    let guard = CancelOnDrop(cancelled.clone());
    let (sender, receiver) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("cpu-workload".into())
        .spawn(move || {
            let result = (|| {
                let core = core_affinity::get_core_ids()
                    .and_then(|cores| cores.into_iter().next())
                    .ok_or(WorkloadError::NoAvailableCpu)?;
                if !core_affinity::set_for_current(core) {
                    return Err(WorkloadError::AffinityFailed(core.id));
                }
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_time()
                    .build()
                    .map_err(WorkloadError::WorkerRuntime)?;
                Ok(runtime.block_on(simulate(
                    cpu_percent,
                    target,
                    Some(core.id),
                    Some(&cancelled),
                )))
            })();
            let _ = sender.send(result);
        })
        .map_err(WorkloadError::WorkerStart)?;
    let result = receiver.await.map_err(|_| WorkloadError::WorkerStopped)?;
    drop(guard);
    result
}

async fn simulate(
    cpu_percent: u8,
    target: Duration,
    affinity_cpu: Option<usize>,
    cancelled: Option<&AtomicBool>,
) -> WorkloadSnapshot {
    let started = Instant::now();
    let mut busy = Duration::ZERO;
    #[cfg(all(test, target_os = "windows"))]
    let mut sampled_cpus = Vec::new();

    while started.elapsed() < target && !cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed))
    {
        #[cfg(all(test, target_os = "windows"))]
        sampled_cpus.push(current_processor_number());
        let slice_start = started.elapsed();
        let slice_end = (slice_start + SLICE).min(target);
        // Make up for timer oversleep in later slices, without exceeding this slice.
        let busy_duration = busy_for_slice(slice_start, slice_end, busy, cpu_percent);
        let busy_started = Instant::now();
        while busy_started.elapsed() < busy_duration && started.elapsed() < target {
            std::hint::black_box(std::hint::black_box(1_u64).wrapping_mul(31));
        }
        busy += busy_started.elapsed().min(busy_duration);

        if cpu_percent < MAX_CPU_PERCENT {
            tokio::time::sleep_until(tokio::time::Instant::from_std(started + slice_end)).await;
        } else {
            tokio::task::yield_now().await;
        }
    }

    let observed_duration = started.elapsed();
    let observed_cpu_percent = if observed_duration.is_zero() {
        0.0
    } else {
        busy.as_secs_f64() / observed_duration.as_secs_f64() * 100.0
    };

    WorkloadSnapshot {
        target_cpu_percent: cpu_percent,
        target_duration_ms: target.as_millis() as u64,
        observed_duration_ms: observed_duration.as_millis() as u64,
        observed_cpu_percent,
        affinity_cpu,
        #[cfg(all(test, target_os = "windows"))]
        sampled_cpus,
    }
}

#[cfg(all(test, target_os = "windows"))]
fn current_processor_number() -> usize {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcessorNumber() -> u32;
    }
    // The Windows API has no preconditions or pointer arguments.
    unsafe { GetCurrentProcessorNumber() as usize }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_inputs_validate_and_cap_duration() {
        let request = from_values(Some("30"), Some(&u64::MAX.to_string()), Some("true"))
            .unwrap()
            .unwrap();
        assert_eq!(request.duration, MAX_WORKLOAD_DURATION);
        assert!(request.affinity);
        assert!(from_values(Some("101"), Some("1"), None).is_err());
        assert!(from_values(Some("30"), Some("1"), Some("yes")).is_err());
        assert!(from_values(None, None, Some("true")).is_err());
        assert!(from_values(None, None, None).unwrap().is_none());
        assert!(from_values(Some("30"), None, None).is_err());
        assert!(from_values(None, Some("1"), None).is_err());
        assert_eq!(
            capped_duration(MAX_WORKLOAD_DURATION - Duration::from_millis(1)),
            MAX_WORKLOAD_DURATION - Duration::from_millis(1)
        );
        assert_eq!(
            capped_duration(MAX_WORKLOAD_DURATION),
            MAX_WORKLOAD_DURATION
        );
        assert_eq!(
            capped_duration(MAX_WORKLOAD_DURATION + Duration::from_millis(1)),
            MAX_WORKLOAD_DURATION
        );
        assert_eq!(capped_duration(Duration::MAX), MAX_WORKLOAD_DURATION);
    }

    #[test]
    fn busy_slice_compensates_for_timer_oversleep() {
        assert_eq!(
            busy_for_slice(
                Duration::from_millis(64),
                Duration::from_millis(114),
                Duration::from_millis(15),
                30,
            ),
            Duration::from_micros(19_200)
        );
        assert_eq!(
            busy_for_slice(
                Duration::from_millis(99),
                Duration::from_millis(100),
                Duration::ZERO,
                100,
            ),
            Duration::from_millis(1)
        );
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn affinity_keeps_work_on_selected_processor() {
        let result = simulate_cpu_load(30, Duration::from_millis(300), true)
            .await
            .expect("pinned workload");
        let cpu = result.affinity_cpu.expect("selected CPU");
        assert!(result.sampled_cpus.len() >= 3);
        assert!(
            result.sampled_cpus.iter().all(|sample| *sample == cpu),
            "expected CPU {cpu}, observed {:?}",
            result.sampled_cpus
        );
    }
}
