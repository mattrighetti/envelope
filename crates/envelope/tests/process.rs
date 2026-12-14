//! Cargo runs this executable without the parallel test harness.
use std::env;

use envelope::{Variables, apply_to_process};

fn main() {
    let prefix = format!("ENVELOPE_TEST_{}", std::process::id());
    let first = format!("{prefix}_A");
    let second = format!("{prefix}_B");
    assert!(env::var_os(&first).is_none());
    assert!(env::var_os(&second).is_none());

    let mut vars = Variables::from([
        (first.clone(), "original".into()),
        (second.clone(), "bad\0value".into()),
    ]);
    // SAFETY: This standalone executable starts no threads or async runtime.
    unsafe { apply_to_process(&vars) }.unwrap_err();
    assert!(env::var_os(&first).is_none());

    vars.remove(&second);
    // SAFETY: The process is still single-threaded.
    unsafe { apply_to_process(&vars) }.unwrap();
    assert_eq!(env::var(&first).unwrap(), "original");

    vars.insert(first.clone(), "replacement".into());
    vars.insert(second.clone(), String::new());
    // SAFETY: The process is still single-threaded.
    unsafe { apply_to_process(&vars) }.unwrap();
    assert_eq!(env::var(first).unwrap(), "original");
    assert_eq!(env::var(second).unwrap(), "");
}
