use tatu::provider::{CheckStatus, Provider};
use tatu::providers::cron::CronProvider;
use tatu::providers::launchd::LaunchdProvider;

/// A fake `crontab` that reads/writes a state file, with the path baked in.
fn fake_crontab(dir: &std::path::Path) -> (String, std::path::PathBuf) {
    let state = dir.join("crontab-state");
    let bin = dir.join("fake-crontab");
    std::fs::write(
        &bin,
        format!(
            "#!/bin/sh\nSTATE='{}'\ncase \"$1\" in\n  -l) if [ -f \"$STATE\" ]; then cat \"$STATE\"; else echo \"no crontab for user\" >&2; exit 1; fi ;;\n  -) cat > \"$STATE\" ;;\nesac\nexit 0\n",
            state.display()
        ),
    )
    .unwrap();
    make_exec(&bin);
    (bin.to_string_lossy().into_owned(), state)
}

/// A fake `launchctl` that records loaded state via a flag file.
fn fake_launchctl(dir: &std::path::Path) -> (String, std::path::PathBuf) {
    let loaded = dir.join("loaded-flag");
    let bin = dir.join("fake-launchctl");
    std::fs::write(
        &bin,
        format!(
            "#!/bin/sh\nLOADED='{}'\ncase \"$1\" in\n  print) if [ -f \"$LOADED\" ]; then echo ok; exit 0; else echo not found >&2; exit 1; fi ;;\n  bootout) rm -f \"$LOADED\" ;;\n  bootstrap) touch \"$LOADED\" ;;\nesac\nexit 0\n",
            loaded.display()
        ),
    )
    .unwrap();
    make_exec(&bin);
    (bin.to_string_lossy().into_owned(), loaded)
}

fn make_exec(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms).unwrap();
}

#[test]
fn cron_block_lifecycle_preserves_dev_entries() {
    let dir = tempfile::tempdir().unwrap();
    let (bin, state) = fake_crontab(dir.path());
    // The dev already owns a personal cron line outside the block.
    std::fs::write(&state, "0 9 * * * /usr/bin/personal-thing\n").unwrap();

    let c = CronProvider {
        entries: vec![
            "*/5 * * * * /bin/bash $HOME/.claude/hooks/token-savior-watchdog.sh".into(),
            "*/10 * * * * /bin/bash $HOME/.claude/hooks/paseo-cost-watchdog.sh".into(),
        ],
        crontab_bin: bin.clone(),
    };

    assert_eq!(c.check().unwrap(), CheckStatus::Missing);
    c.apply(&CheckStatus::Missing).unwrap();
    assert_eq!(c.check().unwrap(), CheckStatus::Ok);

    let text = std::fs::read_to_string(&state).unwrap();
    // dev's own line survived untouched
    assert!(text.contains("/usr/bin/personal-thing"));
    assert!(text.contains("# >>> tatu:cron >>>"));
    assert!(text.contains("token-savior-watchdog.sh"));

    // drift: edit one entry inside the block
    let edited = text.replace("*/5 * * * *", "*/7 * * * *");
    std::fs::write(&state, edited).unwrap();
    assert!(matches!(c.check().unwrap(), CheckStatus::Drift(_)));
    c.apply(&CheckStatus::Drift(vec![])).unwrap();
    assert_eq!(c.check().unwrap(), CheckStatus::Ok);

    // duplicate guard: an identical entry OUTSIDE the block aborts apply
    std::fs::write(
        &state,
        "*/5 * * * * /bin/bash $HOME/.claude/hooks/token-savior-watchdog.sh\n",
    )
    .unwrap();
    assert!(matches!(c.check().unwrap(), CheckStatus::Missing));
    assert!(c.apply(&CheckStatus::Missing).is_err());
}

#[test]
fn launchd_check_apply_and_reload() {
    let dir = tempfile::tempdir().unwrap();
    let (ctl, loaded) = fake_launchctl(dir.path());
    let source = dir.path().join("com.example.watcher.plist");
    std::fs::write(&source, "<?xml version=\"1.0\"?>\n<plist><dict><key>Label</key><string>com.example.watcher</string><key>ProgramArguments</key><array><string>$HOME/.cursor/hooks/watch.py</string></array></dict></plist>\n").unwrap();

    let target_dir = dir.path().join("LaunchAgents");
    std::fs::create_dir_all(&target_dir).unwrap();
    let l = LaunchdProvider {
        label: "com.example.watcher".into(),
        source: source.clone(),
        launchctl_bin: ctl,
        target_dir: Some(target_dir.clone()),
    };

    // target absent on the machine
    assert_eq!(l.check().unwrap(), CheckStatus::Missing);
    l.apply(&CheckStatus::Missing).unwrap();
    assert_eq!(l.check().unwrap(), CheckStatus::Ok);
    assert!(loaded.exists());

    // $HOME was expanded in the installed plist
    let home = std::env::var("HOME").unwrap();
    let installed = std::fs::read_to_string(target_dir.join("com.example.watcher.plist")).unwrap();
    assert!(installed.contains(&format!("{home}/.cursor/hooks/watch.py")));
    assert!(!installed.contains("$HOME"));

    // drift on the plist is detected; apply reloads (bootout + bootstrap)
    std::fs::write(target_dir.join("com.example.watcher.plist"), "<changed/>").unwrap();
    match l.check().unwrap() {
        CheckStatus::Drift(_) => {}
        other => panic!("expected drift, got {other:?}"),
    }
    std::fs::remove_file(&loaded).unwrap(); // also simulate unloaded
    l.apply(&CheckStatus::Drift(vec![])).unwrap();
    assert_eq!(l.check().unwrap(), CheckStatus::Ok);
    assert!(loaded.exists());
}
