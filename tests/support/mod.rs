use std::path::PathBuf;
use std::process::Command;

pub fn find_bun() -> Option<PathBuf> {
    Command::new("which")
        .arg("bun")
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
}
