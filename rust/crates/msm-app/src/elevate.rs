//! Elevation on demand.
//!
//! The manifest is `asInvoker`: Task Scheduler cannot start a `requireAdministrator` exe from a
//! Limited task (0x800702E4), which silently killed the boot agent and every `--shell-open` /
//! `--tray-run` startup. Wrapped user apps therefore start with the user's normal token, and only
//! the control center itself and the commands that change startup state ask for the admin token.

use std::os::windows::io::IntoRawHandle;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TokenElevationType, TokenElevationTypeLimited, TOKEN_ELEVATION_TYPE, TOKEN_QUERY};
use windows::Win32::System::Console::{SetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};
use windows::Win32::System::Threading::{GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};

/// Hidden first argument of an elevated CLI child: `--elevated-relay <file> <command> [args...]`.
pub const RELAY: &str = "--elevated-relay";

#[derive(Debug, PartialEq, Clone, Copy)]
enum Need { Never, Window, SilentWindow, SilentCommand }

fn need(args: &[String]) -> Need {
    let Some(first) = args.first() else { return Need::Window };
    match first.to_lowercase().as_str() {
        // The boot agent never raises a prompt at sign-in; without silent consent it stays unelevated.
        "--agent" | "--start-in-tray" => Need::SilentWindow,
        "start" | "rm" | "remove" | "disable" | "enable" | "--set-enabled" | "--set-app-enabled" | "--add-startup" | "--add-from-path"
        | "--edit-startup" | "--remove-task" | "--toggle-popup" | "--purge" | "--hidden-restore" | "--register-agent"
        | "--repair-rules" | "--verify-switches" | "--protect-disabled" | "--enforce-disabled" | "--enforce-quiet" | "--enforce-enabled"
        | "--reconcile-managed-startups" => Need::SilentCommand,
        _ => Need::Never,
    }
}

/// An administrator running with the filtered UAC token (the only case where elevation helps).
fn has_limited_admin_token() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() { return false; }
        let mut kind = TOKEN_ELEVATION_TYPE::default();
        let mut returned = 0u32;
        let ok = GetTokenInformation(token, TokenElevationType, Some(&mut kind as *mut _ as *mut core::ffi::c_void),
            std::mem::size_of::<TOKEN_ELEVATION_TYPE>() as u32, &mut returned);
        let _ = CloseHandle(token);
        ok.is_ok() && kind == TokenElevationTypeLimited
    }
}

/// UAC policy "Elevate without prompting" for administrators. Read only, never changed here.
fn consent_is_silent() -> bool {
    let key = msm_core::paths::to_wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System");
    let name = msm_core::paths::to_wide("ConsentPromptBehaviorAdmin");
    let mut value = u32::MAX;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), RRF_RT_REG_DWORD,
            None, Some(&mut value as *mut _ as *mut core::ffi::c_void), Some(&mut size))
    };
    status.is_ok() && value == 0
}

/// `runas` drops the caller's environment, so an isolated test run (MSM_STATE_ROOT and friends)
/// must never elevate: the child would work on the live state instead.
pub fn has_test_environment() -> bool {
    std::env::vars_os().any(|(name, _)| name.to_string_lossy().to_uppercase().starts_with("MSM_"))
}

/// Re-runs this exe elevated when the command needs it. `None` means "continue in this process".
pub fn relaunch_if_needed(args: &[String]) -> Option<i32> {
    let need = need(args);
    if need == Need::Never || has_test_environment() || !has_limited_admin_token() { return None; }
    if need != Need::Window && !consent_is_silent() { return None; }
    if need != Need::SilentCommand {
        return run_elevated(args, false);
    }
    let relay = std::env::temp_dir().join(format!("msm-relay-{}-{}.txt", std::process::id(), msm_core::util::tick_ms()));
    std::fs::OpenOptions::new().write(true).create_new(true).open(&relay).ok()?;
    let mut child: Vec<String> = vec![RELAY.into(), relay.to_string_lossy().into_owned()];
    child.extend(args.iter().cloned());
    let code = run_elevated(&child, true);
    if code.is_some() {
        super::attach_console();
        print!("{}", String::from_utf8_lossy(&std::fs::read(&relay).unwrap_or_default()));
    }
    let _ = std::fs::remove_file(&relay);
    code
}

/// Elevated child side: sends stdout and stderr to the caller's relay file, returns the real command.
pub fn enter_relay(args: &[String]) -> Option<Vec<String>> {
    if args.len() < 3 || args[0] != RELAY { return None; }
    let file = std::fs::OpenOptions::new().append(true).open(&args[1]).ok()?;
    let handle = HANDLE(file.into_raw_handle());
    unsafe {
        let _ = SetStdHandle(STD_OUTPUT_HANDLE, handle);
        let _ = SetStdHandle(STD_ERROR_HANDLE, handle);
    }
    Some(args[2..].to_vec())
}

fn run_elevated(args: &[String], wait: bool) -> Option<i32> {
    let exe = msm_core::paths::to_wide(&std::env::current_exe().ok()?.to_string_lossy());
    let parameters = msm_core::paths::to_wide(&args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" "));
    let directory = msm_core::paths::to_wide(&std::env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default());
    let verb = msm_core::paths::to_wide("runas");
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        lpDirectory: PCWSTR(directory.as_ptr()),
        nShow: if wait { SW_HIDE.0 } else { SW_SHOWNORMAL.0 },
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info).ok()?;
        let mut code = 0u32;
        if wait && !info.hProcess.is_invalid() {
            WaitForSingleObject(info.hProcess, INFINITE);
            let _ = GetExitCodeProcess(info.hProcess, &mut code);
        }
        let _ = CloseHandle(info.hProcess);
        Some(code as i32)
    }
}

/// CommandLineToArgvW-compatible quoting.
fn quote(argument: &str) -> String {
    if !argument.is_empty() && !argument.contains([' ', '\t', '"']) { return argument.to_string(); }
    let mut out = String::from("\"");
    let mut slashes = 0usize;
    for c in argument.chars() {
        if c == '\\' { slashes += 1; continue; }
        out.push_str(&"\\".repeat(if c == '"' { slashes * 2 + 1 } else { slashes }));
        slashes = 0;
        out.push(c);
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> { values.iter().map(|v| v.to_string()).collect() }

    #[test]
    fn wrapped_apps_and_queries_never_elevate() {
        for command in ["--shell-open", "--tray-run", "--smoke", "--list", "starts", "--task-walk", "--state-store-worker", RELAY] {
            assert_eq!(need(&args(&[command, "x"])), Need::Never, "{command}");
        }
    }

    #[test]
    fn control_center_agent_and_mutations_elevate() {
        assert_eq!(need(&[]), Need::Window);
        assert_eq!(need(&args(&["--agent"])), Need::SilentWindow);
        assert_eq!(need(&args(&["RM", "x"])), Need::SilentCommand);
        assert_eq!(need(&args(&["--set-enabled", "id", "true"])), Need::SilentCommand);
    }

    #[test]
    fn quoting_round_trips() {
        assert_eq!(quote("plain"), "plain");
        assert_eq!(quote(""), "\"\"");
        assert_eq!(quote(r"C:\My App\"), r#""C:\My App\\""#);
        assert_eq!(quote(r#"a "b" c"#), r#""a \"b\" c""#);
    }
}
