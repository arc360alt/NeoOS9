// Record which commit this build came from (for Software Update), and the
// recent commit messages (for What's New).
use std::process::Command;

fn git(args: &[&str]) -> String {
    Command::new("git")
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn main() {
    let commit = git(&["rev-parse", "HEAD"]);
    println!("cargo:rustc-env=NEOOS9_COMMIT={commit}");
    // "hash US subject RS hash US subject …" (no newlines allowed here).
    let log = git(&["log", "-40", "--format=%H%x1f%s%x1e"]).replace(['\n', '\r'], "");
    println!("cargo:rustc-env=NEOOS9_LOG={log}");
    for p in ["../../.git/HEAD", "../../.git/refs/heads", "../../.git/packed-refs"] {
        println!("cargo:rerun-if-changed={p}");
    }
}
