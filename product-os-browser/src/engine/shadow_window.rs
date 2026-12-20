//! Platform hooks to hide browser windows for Shadow Mode (`OffScreen`).
//!
//! Gecko: native platform hide (off-screen position + minimize).
//! Chromium: native platform hide (osascript / xdotool) — no DevTools protocol.

use crate::config::{ShadowMode, SHADOW_OFFSCREEN_X, SHADOW_OFFSCREEN_Y};
use std::sync::atomic::{AtomicBool, Ordering};
static ACCESSIBILITY_WARNING_EMITTED: AtomicBool = AtomicBool::new(false);

/// Chromium launch flags for Shadow Mode (platform hide only).
pub fn shadow_launch_args() -> Vec<String> {
    Vec::new()
}

/// Gecko launch flags for Shadow Mode (isolated instance; hide via platform).
pub fn gecko_shadow_launch_args() -> Vec<String> {
    vec!["--no-remote".to_string()]
}

/// Extract `--user-data-dir` from engine launch args (used to scope hide to one session).
pub fn user_data_dir_from_launch_args(args: &[String]) -> Option<String> {
    args.iter().find_map(|arg| {
        arg.strip_prefix("--user-data-dir=")
            .map(|path| path.to_string())
    })
}

/// Map engine kind to OS process name for UI scripting.
#[cfg(test)]
pub fn process_name_for_kind(kind: &str) -> &'static str {
    match kind.trim().to_ascii_lowercase().as_str() {
        "firefox" | "gecko" => "firefox",
        "chrome" | "chromium" => "Google Chrome",
        "edge" => "Microsoft Edge",
        "brave" => "Brave Browser",
        _ => "Google Chrome",
    }
}

/// After spawning a headed engine, hide its window once.
pub async fn hide_after_spawn(engine_kind: &str, pid: u32, profile_path: Option<&str>) {
    if pid == 0 {
        return;
    }
    hide_via_platform(engine_kind, pid, profile_path).await;
}

async fn hide_via_platform(engine_kind: &str, root_pid: u32, profile_path: Option<&str>) {
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let pids = if engine_kind == "firefox" {
        vec![root_pid]
    } else {
        collect_target_pids(root_pid, profile_path)
    };
    for target_pid in pids {
        match hide_platform_native(engine_kind, target_pid).await {
            Ok(()) => (),
            Err(_e) => (),
        }
    }
}

/// Keep re-hiding for headed Shadow Mode (windows may restore after navigation).
pub fn spawn_shadow_hide_maintainer(
    engine_kind: &'static str,
    root_pid: u32,
    profile_path: Option<String>,
) {
    if root_pid == 0 {
        return;
    }
    if engine_kind == "firefox" {
        // Off-screen prefs handle placement; platform minimize is one-shot in hide_after_spawn.
        return;
    }
    tokio::spawn(async move {
        let duration = std::env::var("AGENT_BROWSER_SHADOW_HIDE_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(90);
        let interval_ms = std::env::var("AGENT_BROWSER_SHADOW_HIDE_INTERVAL_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(3_000);
        let attempts = duration.saturating_mul(1000) / interval_ms.max(1);
        let profile = profile_path.as_deref();
        for _ in 0..attempts {
            hide_via_platform(engine_kind, root_pid, profile).await;
            tokio::time::sleep(std::time::Duration::from_millis(interval_ms)).await;
        }
    });
}

fn collect_target_pids(root_pid: u32, profile_path: Option<&str>) -> Vec<u32> {
    let mut pids = vec![root_pid];
    if let Some(profile) = profile_path {
        for pid in pids_for_profile_path(profile) {
            if !pids.contains(&pid) {
                pids.push(pid);
            }
        }
    }
    pids
}

#[cfg(unix)]
fn pids_for_profile_path(profile_path: &str) -> Vec<u32> {
    let output = match std::process::Command::new("pgrep")
        .arg("-f")
        .arg(profile_path)
        .output()
    {
        Ok(output) if output.status.success() => output,
        _ => return Vec::new(),
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.trim().parse::<u32>().ok())
        .filter(|pid| *pid > 0)
        .collect()
}

#[cfg(not(unix))]
fn pids_for_profile_path(_profile_path: &str) -> Vec<u32> {
    Vec::new()
}

fn emit_accessibility_setup_warning(error: &str) {
    if !error.contains("Not authorised")
        && !error.contains("not authorized")
        && !error.contains("-1743")
    {
        return;
    }
    if ACCESSIBILITY_WARNING_EMITTED.swap(true, Ordering::SeqCst) {
        return;
    }
}

#[cfg(target_os = "macos")]
async fn hide_platform_native(_engine_kind: &str, pid: u32) -> Result<(), String> {
    let script = format!(
        r#"tell application "System Events"
  repeat with p in processes
    if unix id of p is {pid} then
      repeat with w in windows of p
        try
          set position of w to {{{x}, {y}}}
        end try
        try
          set miniaturized of w to true
        end try
      end repeat
      exit repeat
    end if
  end repeat
end tell"#,
        x = SHADOW_OFFSCREEN_X,
        y = SHADOW_OFFSCREEN_Y,
    );
    let output = tokio::process::Command::new("osascript")
        .arg("-e")
        .arg(&script)
        .output()
        .await
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        emit_accessibility_setup_warning(&stderr);
        return Err(format!("osascript failed: {stderr}"));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
async fn hide_platform_native(_engine_kind: &str, pid: u32) -> Result<(), String> {
    tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    let output = tokio::process::Command::new("sh")
        .arg("-c")
        .arg(format!(
            "WID=$(xdotool search --pid {pid} 2>/dev/null | head -1); \
             if [ -n \"$WID\" ]; then \
               xdotool windowmove \"$WID\" {x} {y}; \
               xdotool windowminimize \"$WID\"; \
             fi",
            x = SHADOW_OFFSCREEN_X,
            y = SHADOW_OFFSCREEN_Y,
        ))
        .output()
        .await
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("xdotool failed: {stderr}"));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
async fn hide_platform_native(_engine_kind: &str, _pid: u32) -> Result<(), String> {
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
async fn hide_platform_native(_engine_kind: &str, _pid: u32) -> Result<(), String> {
    Ok(())
}

/// Whether Shadow Mode should use off-screen / hidden window placement.
pub fn is_offscreen(config: &crate::config::Browser) -> bool {
    config.shadow_mode == ShadowMode::OffScreen && !config.headless
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_name_mapping() {
        assert_eq!(process_name_for_kind("firefox"), "firefox");
        assert_eq!(process_name_for_kind("chromium"), "Google Chrome");
    }

    #[test]
    fn user_data_dir_extracted_from_args() {
        let args = vec![
            "--user-data-dir=/tmp/profile-abc".to_string(),
            "https://example.com".to_string(),
        ];
        assert_eq!(
            user_data_dir_from_launch_args(&args),
            Some("/tmp/profile-abc".to_string())
        );
    }

    #[test]
    fn shadow_launch_args_empty_without_devtools_port() {
        let args = shadow_launch_args();
        assert!(args.is_empty());
        assert!(!args.iter().any(|a| a == "--remote-debugging-port=0"));
        assert!(!args.iter().any(|a| a == "--enable-automation"));
    }

    #[test]
    fn gecko_shadow_launch_args_use_platform_hide_not_bidi() {
        let args = gecko_shadow_launch_args();
        assert!(args.iter().any(|a| a == "--no-remote"));
        assert!(!args.iter().any(|a| a == "--remote-debugging-port=0"));
        assert!(!args.iter().any(|a| a == "--new-instance"));
        assert!(!args.iter().any(|a| a == "--marionette"));
        assert!(!args.iter().any(|a| a == "--start-debugger-server"));
    }
}
