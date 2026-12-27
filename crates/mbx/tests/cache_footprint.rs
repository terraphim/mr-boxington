use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, SystemTime};

fn mbx(cache: &Path, args: &[&str], extra_env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mbx"));
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("MBX_") {
            command.env_remove(name);
        }
    }
    command
        .env("HOME", cache)
        .env("MBX_CACHE_DIR", cache)
        .env("MBX_TARGET_ROOT", cache.join("targets"))
        .env("MBX_GC_AUTO", "0")
        .env("MBX_GC_MIN_FREE_SIZE", "none");
    for (name, value) in extra_env {
        command.env(name, value);
    }
    command.args(args).output().unwrap()
}

fn write_file(path: &Path, bytes: &[u8], age: Option<Duration>) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
    if let Some(age) = age {
        OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(SystemTime::now() - age))
            .unwrap();
    }
    path.to_path_buf()
}

fn directory_bytes(root: &Path) -> u64 {
    let mut total = 0;
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if metadata.is_dir() {
                pending.push(entry.path());
            } else if metadata.is_file() {
                total += metadata.len();
            }
        }
    }
    total
}

fn parse_json(output: &Output) -> serde_json::Value {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn cache_footprint_matches_cache_directory() {
    let root = tempfile::tempdir().unwrap();
    let cache = root.path();
    let store = cache.join("actions");
    let identity = "a".repeat(64);
    write_file(&store.join("cas/v1/object"), &[b'x'; 100], None);
    write_file(
        &store.join(format!("task-manifests/v1/{identity}.bin")),
        &[b'x'; 200],
        None,
    );
    write_file(
        &store.join(format!("task-manifests/v1/locks/{identity}.lock")),
        &[b'x'; 10],
        None,
    );
    write_file(
        &store.join(format!("task-manifests/compilers/v1/{identity}.json")),
        &[b'x'; 20],
        None,
    );
    write_file(&store.join("sessions/v1/session.jsonl"), &[b'x'; 30], None);
    write_file(
        &store.join("build-receipts/v1/checkouts/receipt.json"),
        &[b'x'; 40],
        None,
    );
    write_file(&store.join("checkouts/v1/record.json"), &[b'x'; 50], None);
    write_file(&store.join("import-staging/claim"), &[b'x'; 60], None);
    write_file(
        &cache.join("scheduler/inflight/rustc-one"),
        &[b'x'; 70],
        None,
    );
    write_file(
        &cache.join("build-server/inputs/aa/aa-input"),
        &[b'x'; 80],
        None,
    );
    write_file(&cache.join("junk.bin"), &[b'x'; 15], None);

    let output = mbx(cache, &["stats", "--json"], &[]);
    let report = parse_json(&output);
    let direct = directory_bytes(cache);
    let cache_report = &report["cache"];
    assert_eq!(report["version"], 1);
    assert_eq!(cache_report["total_bytes"], direct);
    assert_eq!(cache_report["cache_dir_bytes"], direct);
    assert_eq!(direct, 675);
    assert_eq!(cache_report["bytes"], 100);
    assert_eq!(cache_report["task_manifests"], 1);
    assert_eq!(cache_report["task_manifest_bytes"], 200);
    assert_eq!(cache_report["task_manifest_locks"], 1);
    assert_eq!(cache_report["task_manifest_lock_bytes"], 10);
    assert_eq!(cache_report["compiler_records"], 1);
    assert_eq!(cache_report["compiler_record_bytes"], 20);
    assert_eq!(cache_report["session_stream_bytes"], 30);
    assert_eq!(cache_report["build_receipt_bytes"], 40);
    assert_eq!(cache_report["checkout_record_bytes"], 50);
    assert_eq!(cache_report["staging_bytes"], 60);
    assert_eq!(cache_report["scheduler_flight_bytes"], 70);
    assert_eq!(cache_report["metadata_bytes"], 480);
    assert_eq!(cache_report["build_server_input_bytes"], 80);
    assert_eq!(cache_report["managed_bytes"], 580);
    assert_eq!(cache_report["other_bytes"], 15);
}

#[test]
fn gc_dry_run_then_real_run_removes_same_metadata() {
    let root = tempfile::tempdir().unwrap();
    let cache = root.path();
    let store = cache.join("actions");
    let old = Duration::from_secs(3 * 24 * 60 * 60);
    let young = Duration::from_secs(60);
    let old_id = "1".repeat(64);
    let young_id = "2".repeat(64);
    let locked_id = "3".repeat(64);
    let orphan_record_id = "4".repeat(64);
    let orphan_lock_id = "5".repeat(64);
    let old_manifest = write_file(
        &store.join(format!("task-manifests/v1/{old_id}.bin")),
        &[b'x'; 100],
        Some(old),
    );
    write_file(
        &store.join(format!("task-manifests/v1/locks/{old_id}.lock")),
        b"",
        Some(old),
    );
    let young_manifest = write_file(
        &store.join(format!("task-manifests/v1/{young_id}.bin")),
        &[b'x'; 50],
        Some(young),
    );
    write_file(
        &store.join(format!("task-manifests/v1/locks/{young_id}.lock")),
        b"",
        Some(young),
    );
    let locked_manifest = write_file(
        &store.join(format!("task-manifests/v1/{locked_id}.bin")),
        &[b'x'; 80],
        Some(old),
    );
    let locked_lock = write_file(
        &store.join(format!("task-manifests/v1/locks/{locked_id}.lock")),
        b"",
        Some(old),
    );
    let held_manifest = OpenOptions::new().write(true).open(&locked_lock).unwrap();
    held_manifest.lock().unwrap();
    let old_record = write_file(
        &store.join(format!("task-manifests/compilers/v1/{old_id}.json")),
        b"{}",
        Some(old),
    );
    let orphan_record = write_file(
        &store.join(format!(
            "task-manifests/compilers/v1/{orphan_record_id}.json"
        )),
        b"{}",
        Some(old),
    );
    let orphan_lock = write_file(
        &store.join(format!("task-manifests/v1/locks/{orphan_lock_id}.lock")),
        b"",
        Some(old),
    );

    let inflight = cache.join("scheduler/inflight");
    let flight_age = Duration::from_secs(31 * 24 * 60 * 60);
    let old_flight = [
        ("rustc-old", 10),
        ("rustc-old.prediction", 20),
        ("rustc-old.attempt", 30),
        ("rustc-old.owner", 40),
    ]
    .map(|(name, bytes)| write_file(&inflight.join(name), &vec![b'x'; bytes], Some(flight_age)));
    let held_base = write_file(&inflight.join("rustc-held"), &[b'x'; 10], Some(flight_age));
    let held_owner = write_file(
        &inflight.join("rustc-held.owner"),
        &[b'x'; 15],
        Some(flight_age),
    );
    let held_flight = OpenOptions::new().write(true).open(&held_base).unwrap();
    held_flight.lock().unwrap();
    let fresh_base = write_file(&inflight.join("rustc-new"), &[b'x'; 10], Some(young));
    let fresh_prediction = write_file(
        &inflight.join("rustc-new.prediction"),
        &[b'x'; 20],
        Some(young),
    );

    let preview = parse_json(&mbx(cache, &["gc", "--dry-run", "--json"], &[]));
    assert_eq!(preview["version"], 1);
    assert_eq!(preview["action_store"]["removed_task_manifests"], 1);
    assert_eq!(preview["action_store"]["removed_task_manifest_bytes"], 100);
    assert_eq!(preview["action_store"]["remaining_task_manifests"], 2);
    assert_eq!(
        preview["action_store"]["remaining_task_manifest_bytes"],
        130
    );
    assert_eq!(preview["scheduler"]["removed_bases"], 1);
    assert_eq!(preview["scheduler"]["removed_files"], 4);
    assert_eq!(preview["scheduler"]["removed_bytes"], 100);
    assert_eq!(preview["scheduler"]["kept_active"], 1);
    assert_eq!(preview["scheduler"]["remaining_bases"], 2);
    assert_eq!(preview["scheduler"]["over_limit"], false);
    assert!(old_manifest.exists());
    assert!(old_flight.iter().all(|path| path.exists()));

    let real = parse_json(&mbx(cache, &["gc", "--json"], &[]));
    assert_eq!(real["version"], 1);
    assert_eq!(real["action_store"], preview["action_store"]);
    assert_eq!(real["scheduler"], preview["scheduler"]);
    assert!(!old_manifest.exists());
    assert!(!old_record.exists());
    assert!(!orphan_record.exists());
    assert!(!orphan_lock.exists());
    assert!(young_manifest.exists());
    assert!(locked_manifest.exists());
    assert!(old_flight.iter().all(|path| !path.exists()));
    assert!(held_base.exists());
    assert!(held_owner.exists());
    assert!(fresh_base.exists());
    assert!(fresh_prediction.exists());
    drop(held_flight);
    drop(held_manifest);
}

#[test]
fn gc_total_budget_includes_scheduler_bytes() {
    let root = tempfile::tempdir().unwrap();
    let cache = root.path();
    let object = write_file(&cache.join("actions/cas/v1/object"), &[b'x'; 200], None);
    write_file(
        &cache.join("scheduler/inflight/rustc-big"),
        &[b'x'; 500],
        None,
    );

    let report = parse_json(&mbx(
        cache,
        &["gc", "--json"],
        &[("MBX_GC_MAX_TOTAL_SIZE", "600B")],
    ));

    assert!(
        !object.exists(),
        "scheduler bytes reduce the store content budget"
    );
    assert_eq!(report["cache_total"]["max_total_bytes"], 600);
    assert!(
        report["cache_total"]["remaining_managed_bytes"]
            .as_u64()
            .unwrap()
            <= 600
    );
    assert_eq!(report["scheduler"]["remaining_bases"], 1);
    assert_eq!(report["scheduler"]["remaining_bytes"], 500);
}

#[test]
fn gc_total_budget_excludes_build_server_inputs() {
    let root = tempfile::tempdir().unwrap();
    let cache = root.path();
    let object = write_file(&cache.join("actions/cas/v1/object"), &[b'x'; 200], None);
    let input = write_file(
        &cache.join("build-server/inputs/aa/aa-input"),
        &[b'x'; 400],
        None,
    );

    let report = parse_json(&mbx(
        cache,
        &["gc", "--json"],
        &[("MBX_GC_MAX_TOTAL_SIZE", "300B")],
    ));

    assert!(
        object.exists(),
        "build-server inputs do not consume gc.max_total_size"
    );
    assert!(input.exists());
    assert_eq!(report["build_server"]["remaining_bytes"], 400);
    assert_eq!(report["cache_total"]["max_total_bytes"], 300);
    assert!(
        report["cache_total"]["remaining_managed_bytes"]
            .as_u64()
            .unwrap()
            <= 300
    );
}

#[test]
fn gc_report_v1_serializes_new_sections() {
    let root = tempfile::tempdir().unwrap();
    let cache = root.path();
    let report = parse_json(&mbx(cache, &["gc", "--dry-run", "--json"], &[]));
    assert_eq!(report["version"], 1);
    for field in [
        "removed_task_manifest_bytes",
        "remaining_task_manifests",
        "remaining_task_manifest_bytes",
        "protected_task_manifests",
        "protected_task_manifest_bytes",
        "task_manifests_over_limit",
        "remaining_metadata_bytes",
        "remaining_store_bytes",
    ] {
        assert!(
            report["action_store"].get(field).is_some(),
            "missing action_store.{field}"
        );
    }
    for field in [
        "removed_bases",
        "removed_files",
        "removed_bytes",
        "kept_active",
        "remaining_bases",
        "remaining_bytes",
        "over_limit",
    ] {
        assert!(
            report["scheduler"].get(field).is_some(),
            "missing scheduler.{field}"
        );
    }
    for field in ["remaining_managed_bytes", "max_total_bytes", "over_budget"] {
        assert!(
            report["cache_total"].get(field).is_some(),
            "missing cache_total.{field}"
        );
    }
}

#[test]
fn cache_stats_reports_metadata_and_directory_totals() {
    let root = tempfile::tempdir().unwrap();
    let cache = root.path();
    let identity = "c".repeat(64);
    write_file(&cache.join("actions/cas/v1/object"), &[b'x'; 100], None);
    write_file(
        &cache.join(format!("actions/task-manifests/v1/{identity}.bin")),
        &[b'x'; 200],
        None,
    );
    write_file(
        &cache.join("build-server/inputs/aa/aa-input"),
        &[b'x'; 50],
        None,
    );

    let report = parse_json(&mbx(cache, &["cache", "stats", "--json"], &[]));

    assert_eq!(report["version"], 1);
    assert_eq!(report["total_bytes"], 100);
    assert_eq!(report["combined_total_bytes"], 100);
    assert_eq!(report["metadata_bytes"], 200);
    assert_eq!(report["managed_bytes"], 300);
    assert_eq!(report["cache_dir_bytes"], 350);
    assert_eq!(report["build_server_input_bytes"], 50);
    assert_eq!(report["other_bytes"], 0);
}

#[test]
fn gc_reports_protected_manifest_over_its_cap() {
    let root = tempfile::tempdir().unwrap();
    let cache = root.path();
    let store = cache.join("actions");
    let identity = "7".repeat(64);
    // Sparse: the manifest byte cap counts logical bytes, not blocks on disk.
    let manifest = store.join(format!("task-manifests/v1/{identity}.bin"));
    std::fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    std::fs::File::create(&manifest)
        .unwrap()
        .set_len(65 * 1024 * 1024)
        .unwrap();
    let lock = write_file(
        &store.join(format!("task-manifests/v1/locks/{identity}.lock")),
        b"",
        None,
    );
    let held = OpenOptions::new().write(true).open(&lock).unwrap();
    held.lock().unwrap();
    // `gc.max_total_size` narrows the manifest byte cap to max(64 MiB, total/8).
    let env = [("MBX_GC_MAX_TOTAL_SIZE", "64MiB")];

    let preview = parse_json(&mbx(cache, &["gc", "--dry-run", "--json"], &env));
    let action_store = &preview["action_store"];
    assert_eq!(action_store["protected_task_manifests"], 1);
    assert_eq!(
        action_store["protected_task_manifest_bytes"],
        65 * 1024 * 1024
    );
    assert_eq!(action_store["task_manifests_over_limit"], true);
    assert!(manifest.exists());

    let real = parse_json(&mbx(cache, &["gc", "--json"], &env));
    assert_eq!(real["action_store"], preview["action_store"]);

    let text = mbx(cache, &["gc"], &env);
    assert!(
        text.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&text.stderr)
    );
    let stdout = String::from_utf8_lossy(&text.stdout);
    assert!(
        stdout.contains("1 protected task manifests")
            && stdout.contains("over the task manifest cap"),
        "stdout: {stdout}"
    );
    assert!(manifest.exists());
    drop(held);
}

#[test]
fn gc_low_disk_keeps_protected_manifest_overage() {
    let root = tempfile::tempdir().unwrap();
    let cache = root.path();
    let store = cache.join("actions");
    let identity = "8".repeat(64);
    let manifest = store.join(format!("task-manifests/v1/{identity}.bin"));
    std::fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    std::fs::File::create(&manifest)
        .unwrap()
        .set_len(65 * 1024 * 1024)
        .unwrap();
    let lock = write_file(
        &store.join(format!("task-manifests/v1/locks/{identity}.lock")),
        b"",
        None,
    );
    let held = OpenOptions::new().write(true).open(&lock).unwrap();
    held.lock().unwrap();
    let env = [
        ("MBX_GC_MAX_TOTAL_SIZE", "64MiB"),
        ("MBX_GC_MIN_FREE_SIZE", "1TiB"),
    ];

    let real = parse_json(&mbx(cache, &["gc", "--json"], &env));
    let action_store = &real["action_store"];
    assert_eq!(action_store["protected_task_manifests"], 1);
    assert_eq!(
        action_store["protected_task_manifest_bytes"],
        65 * 1024 * 1024
    );
    assert_eq!(action_store["task_manifests_over_limit"], true);
    assert!(manifest.exists());
    drop(held);
}
