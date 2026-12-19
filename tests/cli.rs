// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]

use std::process::Command;

#[test]
fn cli_help_and_patch_series_workflow() {
    // Arrange
    let bin = env!("CARGO_BIN_EXE_quilt");
    let root = std::env::temp_dir().join(format!(
        "sigmaos-quilt-it-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let root_arg = format!("--root={}", root.display());

    // Act
    let help = Command::new(bin).arg("--help").output().expect("help");
    let new_patch = Command::new(bin)
        .args([&root_arg, "new", "0001-sigma.patch"])
        .output()
        .expect("new");
    let series = Command::new(bin)
        .args([&root_arg, "series"])
        .output()
        .expect("series");
    let bad = Command::new(bin)
        .arg("--unknown")
        .output()
        .expect("unknown");

    // Assert
    assert!(help.status.success());
    assert!(
        new_patch.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&new_patch.stderr)
    );
    assert!(String::from_utf8_lossy(&series.stdout).contains("0001-sigma.patch"));
    assert_eq!(bad.status.code(), Some(2));
    let _ = std::fs::remove_dir_all(&root);
}
