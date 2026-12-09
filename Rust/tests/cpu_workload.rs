use std::time::{Duration, Instant};

use bdd_rust_multiprotocol_server::workload::{simulate_cpu_load, WorkloadError};
use sysinfo::{get_current_pid, System};

const MAX_STARTUP_CPU_PERCENT: f32 = 20.0;
const RESOURCE_WAIT_TIMEOUT_SECS: u64 = 30;

/// CPU measurements below compare against ambient machine activity, so wait
/// for the system to be quiet enough to measure reliably, as the controlled
/// workload steps do.
async fn wait_for_system_resources() {
    let start = tokio::time::Instant::now();

    loop {
        let mut system = System::new();
        system.refresh_cpu();
        tokio::time::sleep(Duration::from_millis(500)).await;
        system.refresh_cpu();

        let cpu_percent = system.global_cpu_info().cpu_usage();

        if cpu_percent <= MAX_STARTUP_CPU_PERCENT {
            println!("System resources available: CPU usage is {cpu_percent:.1}%");
            return;
        }

        println!(
            "Waiting for system resource: CPU usage is {cpu_percent:.1}% \
             (target: <= {MAX_STARTUP_CPU_PERCENT:.1}%)"
        );

        if start.elapsed().as_secs() >= RESOURCE_WAIT_TIMEOUT_SECS {
            panic!(
                "Timed out waiting for system resources: CPU usage remained \
                 above {MAX_STARTUP_CPU_PERCENT:.1}%"
            );
        }
    }
}

#[tokio::test]
async fn cpu_workload_uses_requested_share_and_duration() {
    wait_for_system_resources().await;

    let pid = get_current_pid().expect("current process ID");
    let mut system = System::new();
    assert!(system.refresh_process(pid));

    let started = Instant::now();
    let result = simulate_cpu_load(30, Duration::from_secs(2), false)
        .await
        .expect("valid load");
    let elapsed = started.elapsed();
    assert!(system.refresh_process(pid));
    let cpu_percent = system.process(pid).expect("current process").cpu_usage();
    println!(
        "Unpinned 30% workload measured {cpu_percent:.1}%, estimated {:.1}%",
        result.observed_cpu_percent
    );

    assert!(
        (22.0..=38.0).contains(&cpu_percent),
        "expected approximately 30% of one CPU, measured {cpu_percent:.1}%"
    );
    assert!(
        (Duration::from_secs(2)..Duration::from_millis(2300)).contains(&elapsed),
        "expected a two-second workload, took {elapsed:?}"
    );
    assert_eq!(result.target_cpu_percent, 30);
    assert_eq!(result.target_duration_ms, 2000);
    assert_eq!(result.affinity_cpu, None);

    let zero_duration = simulate_cpu_load(100, Duration::ZERO, false)
        .await
        .expect("zero duration is valid");
    assert_eq!(zero_duration.target_duration_ms, 0);
    assert_eq!(zero_duration.observed_cpu_percent, 0.0);

    assert!(system.refresh_process(pid));
    let idle = simulate_cpu_load(0, Duration::from_millis(800), false)
        .await
        .expect("zero load is valid");
    assert!(system.refresh_process(pid));
    let idle_cpu = system.process(pid).expect("current process").cpu_usage();
    assert!(idle_cpu < 10.0, "zero workload used {idle_cpu:.1}% CPU");
    assert!(idle.observed_duration_ms >= 800);
    assert_eq!(idle.observed_cpu_percent, 0.0);
    assert!(matches!(
        simulate_cpu_load(101, Duration::ZERO, false).await,
        Err(WorkloadError::InvalidCpuPercent(101))
    ));

    let supports_affinity = cfg!(any(
        target_os = "linux",
        target_os = "android",
        target_os = "windows",
        target_os = "freebsd",
        target_os = "netbsd"
    ));
    if supports_affinity {
        assert!(system.refresh_process(pid));
        let started = Instant::now();
        let pinned = simulate_cpu_load(30, Duration::from_secs(2), true)
            .await
            .expect("pinned workload");
        let elapsed = started.elapsed();
        assert!(system.refresh_process(pid));
        let measured = system.process(pid).expect("current process").cpu_usage();
        println!(
            "Pinned 30% workload measured {measured:.1}%, estimated {:.1}%",
            pinned.observed_cpu_percent
        );
        assert!(
            (22.0..=38.0).contains(&measured),
            "pinned CPU usage: {measured:.1}%"
        );
        assert!((Duration::from_secs(2)..Duration::from_millis(2300)).contains(&elapsed));
        assert!(pinned.affinity_cpu.is_some());
        assert!(pinned.observed_duration_ms >= 2000);
    } else {
        assert!(matches!(
            simulate_cpu_load(30, Duration::ZERO, true).await,
            Err(WorkloadError::AffinityUnsupported)
        ));
    }

    for affinity in [false, true] {
        if affinity && !supports_affinity {
            continue;
        }
        assert!(system.refresh_process(pid));
        let task = tokio::spawn(simulate_cpu_load(100, Duration::from_secs(10), affinity));
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert!(system.refresh_process(pid));
        let active_cpu = system.process(pid).expect("current process").cpu_usage();
        println!("100% workload with affinity={affinity} measured {active_cpu:.1}%");
        assert!(
            (70.0..=115.0).contains(&active_cpu),
            "100% workload with affinity={affinity} used {active_cpu:.1}% CPU"
        );

        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(system.refresh_process(pid));
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(system.refresh_process(pid));
        let cancelled_cpu = system.process(pid).expect("current process").cpu_usage();
        println!("Cancelled workload with affinity={affinity} measured {cancelled_cpu:.1}%");
        assert!(
            cancelled_cpu < 10.0,
            "cancelled workload with affinity={affinity} still used {cancelled_cpu:.1}% CPU"
        );
    }
}
