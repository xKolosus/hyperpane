//! Records the commit being built, so benchmark rows say which code they measured
//! (`env!("HYPERPANE_COMMIT")`, "unknown" outside a git checkout; "+dirty" with changes).
use std::path::Path;

fn main() {
    // Cargo runs this again on every build while a watched file is missing, which would compile
    // the library each time: watch only what is there. A package from crates.io has no examples.
    for dir in ["src", "examples"] {
        // Uncommitted changes to the code change "+dirty" too.
        if Path::new(dir).exists() {
            println!("cargo:rerun-if-changed={dir}");
        }
    }
    // Hyperpane's own checkout only: a copy of the package inside someone else's repository
    // must not report that repository's commit. (`.git` is a file in a worktree.)
    if !Path::new(".git").exists() {
        println!("cargo:rustc-env=HYPERPANE_COMMIT=unknown");
        return;
    }
    let run = |args: &[&str]| std::process::Command::new("git").arg("--no-optional-locks").args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    let commit = run(&["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "unknown".into());
    // Measurements written to out/ are results, not code: they never make a build "+dirty".
    let dirty = run(&["status", "--porcelain", "--untracked-files=no", "--", ".", ":(exclude)out"]).is_some_and(|s| !s.is_empty());
    println!("cargo:rustc-env=HYPERPANE_COMMIT={commit}{}", if dirty { "+dirty" } else { "" });
    // Asked of git, because a worktree keeps these outside its folder.
    for name in ["HEAD", "index"] {
        if let Some(path) = run(&["rev-parse", "--git-path", name]).filter(|p| Path::new(p).exists()) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
}
