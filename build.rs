//! Records the commit being built, so benchmark rows say which code they measured
//! (`env!("HYPERPANE_COMMIT")`, "unknown" outside a git checkout; "+dirty" with changes).
fn main() {
    let run = |args: &[&str]| std::process::Command::new("git").args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    let commit = run(&["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "unknown".into());
    // Measurements written to out/ are results, not code: they never make a build "+dirty".
    let dirty = run(&["status", "--porcelain", "--untracked-files=no", "--", ".", ":(exclude)out"]).is_some_and(|s| !s.is_empty());
    println!("cargo:rustc-env=HYPERPANE_COMMIT={commit}{}", if dirty { "+dirty" } else { "" });
    println!("cargo:rerun-if-changed=.git/HEAD");
    println!("cargo:rerun-if-changed=.git/index");
    // Uncommitted changes to the code change "+dirty" too.
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=examples");
}
