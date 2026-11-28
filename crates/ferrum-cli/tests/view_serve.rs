//! `view serve` resolves its workspace through the operator configuration,
//! like every agent command: relative names live below `workspace_root`,
//! and a workspace outside the root is refused.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::process::Command;

fn cli() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_ferrum-cli"));
    c.env_remove("FERRUM_AGENT_CONFIG");
    c
}

fn config_with_root(dir: &std::path::Path) -> std::path::PathBuf {
    let root = dir.join("ws");
    std::fs::create_dir_all(&root).unwrap();
    let config = dir.join("agent.toml");
    std::fs::write(&config, format!("[data]\nworkspace_root = {root:?}\n")).unwrap();
    config
}

// covers 25.1-a: the workspace opens like the desktop's, through the config
#[test]
fn a_relative_workspace_is_resolved_below_the_root() {
    let dir = tempfile::tempdir().unwrap();
    let config = config_with_root(dir.path());
    let root = dir.path().join("ws");
    let out = cli()
        .args(["--config", config.to_str().unwrap(), "view", "serve", "-w", "missing", "--port", "0"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "a missing workspace must fail");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains(root.to_str().unwrap()),
        "the error must name the path resolved below the root, not a cwd-relative one: {err}"
    );
}

// covers 25.1-a: the operator's root is a boundary, not a suggestion
#[test]
fn a_workspace_outside_the_root_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let config = config_with_root(dir.path());
    let out = cli()
        .args(["--config", config.to_str().unwrap(), "view", "serve", "-w", "../outside", "--port", "0"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    let envelope: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(envelope["ok"], false);
    assert_eq!(envelope["error"]["code"], "forbidden", "{text}");
}

// covers 25.1-a: an absolute path outside the root is refused as well
#[test]
fn an_absolute_workspace_outside_the_root_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let config = config_with_root(dir.path());
    let outside = dir.path().join("elsewhere");
    let out = cli()
        .args(["--config", config.to_str().unwrap(), "view", "serve", "-w", outside.to_str().unwrap(), "--port", "0"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    let envelope: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(envelope["error"]["code"], "forbidden", "{text}");
}

// covers 25.1-a: a lexical escape through the root normalises away and stays refused
#[test]
fn a_lexical_escape_through_the_root_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let config = config_with_root(dir.path());
    let out = cli()
        .args(["--config", config.to_str().unwrap(), "view", "serve", "-w", "ws/../../outside", "--port", "0"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    let envelope: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(envelope["error"]["code"], "forbidden", "{text}");
}

/// A workspace over a small phantom CT, so `view serve` starts and prints its
/// hello line.
fn workspace_with_phantom(root: &std::path::Path) {
    use ferrum_domain::{Dims3, NoProgress, Volume, VolumeRepository};
    use ferrum_io::{write_nifti, CompositeRepository};
    let study = root.join("study");
    std::fs::create_dir_all(&study).unwrap();
    let nifti = study.join("phantom.nii.gz");
    let dims = Dims3::new(8, 8, 4);
    let values = vec![100.0; dims.voxel_count() as usize];
    let volume = Volume::from_physical(dims, glam::Vec3::ONE, &values).unwrap();
    write_nifti(&volume, &nifti).unwrap();
    let repo = CompositeRepository::default();
    let series = repo.scan(std::slice::from_ref(&nifti), &NoProgress).unwrap();
    let descriptor = series.first().unwrap().clone();
    let mut ws = ferrum_io::workspace::Workspace::create(root, &study, &descriptor, "FERRUM test").unwrap();
    ws.set_modality(Some("CT")).unwrap();
}

/// Starts `view serve`, reads the hello line, then stops the server.
fn hello_line(args: &[&str]) -> serde_json::Value {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    let mut child = cli()
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut line = String::new();
    BufReader::new(stdout).read_line(&mut line).unwrap();
    let _ = child.kill();
    let _ = child.wait();
    serde_json::from_str(&line).unwrap_or_else(|_| panic!("hello line is JSON: {line}"))
}

// covers N1: with no operator configuration the hello line warns, like the
// agent envelopes do.
#[test]
fn no_operator_configuration_warns_in_the_hello_line() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("ws");
    workspace_with_phantom(&root);
    let hello = hello_line(&["view", "serve", "-w", root.to_str().unwrap(), "--port", "0", "--cpu"]);
    let warnings = hello["warnings"].as_array().expect("warnings is an array");
    assert!(
        warnings.iter().any(|w| w.as_str().unwrap_or("").contains("no operator configuration")),
        "the hello line must warn about the missing configuration: {hello}"
    );
}

// covers N1: an operator configuration removes the warning.
#[test]
fn an_operator_configuration_has_no_warning() {
    let dir = tempfile::tempdir().unwrap();
    let config = config_with_root(dir.path());
    let root = dir.path().join("ws").join("ct1");
    workspace_with_phantom(&root);
    let hello = hello_line(&[
        "--config", config.to_str().unwrap(),
        "view", "serve", "-w", "ct1", "--port", "0", "--cpu",
    ]);
    assert_eq!(hello["warnings"].as_array().unwrap().len(), 0, "{hello}");
}
