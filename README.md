# Mich Startup Master

A native Windows 11 control center that shows and manages everything that starts with Windows. One Rust executable, no runtime to install.

It keeps two questions apart that startup tools usually blur:

- **State:** does this registration run at boot or sign-in?
- **Mode:** does the app open a normal window, or start quietly in the system tray?

## Run it

```powershell
.\build\MichStartupMaster.exe
```

The app stays in the system tray. A logon task (`\MichStartupMaster\MichStartupMasterApp`) starts it at sign-in.

## What changed in 3.2.3

- Fixed the app and every wrapped startup (`--shell-open`, `--tray-run`) failing at sign-in with `0x800702E4` when UAC is on. The exe demanded administrator rights, and Task Scheduler refuses to start such an exe from a normal logon task. It now starts with the caller's rights.
- The control center and the commands that change startup state elevate themselves when they need it. If Windows is set to ask for consent, the boot agent does not raise a prompt at sign-in and runs without elevation.
- Apps started through the wrapper no longer inherit administrator rights.
- One build script. It builds, tests, deploys, checks that the logon task really started the app, runs the live gates, and only then writes the deployment marker. A failed deploy restores the previous exe.
- Removed the retired C#/.NET edition, its installer and its helper scripts. They remain in the Git history.

## Startup coverage

- Registry Run, RunOnce, RunOnceEx, RunServices, policy, loaded-user, and 32/64-bit views
- `Win32_StartupCommand` fallback entries, deduplicated against native routes
- Per-user and common Startup folders
- Boot and logon scheduled tasks
- Automatic services and boot/system/automatic drivers
- Winlogon values and notification DLLs, Active Setup, AppInit DLLs, AppCert DLLs
- Image-launch interceptors, Known DLLs, network providers, Winsock catalogs, print monitors, media codecs
- BootExecute/Session Manager and LSA startup packages
- Group Policy startup/logon scripts and executable WMI event consumers
- Explorer startup extensions, shell hooks, icon overlays, and Internet Explorer add-ons
- Microsoft Office add-ins and per-user COM class registrations
- Packaged application StartupTasks

Boot-critical and externally managed routes are shown read-only, with the reason.

## Quiet (tray) mode

- An app with a known native tray launch mode is started that way.
- For other apps, only the first startup window batch is hidden, each window at most once. A window you open later is never hidden again.
- An app without its own tray icon gets one tray controller with **Open** and **Exit**.
- Tray detection for arbitrary third-party apps is not always possible. The audit reports those cases as uncertain.

## Command line

| Command | Purpose |
|---|---|
| `starts` | List every startup registration, merged by app |
| `start <path\|name> [...]` | Add one or more apps to Windows startup, quiet when possible |
| `rm <name\|path\|id> [...]` | Remove one or more apps from startup, with a restorable backup |
| `--list` | JSON inventory |
| `--set-enabled <id> <true\|false>` | Change one route and verify the result |
| `--toggle-popup <id>` | Switch a route between Window and Quiet |
| `--smoke` | Read-only inventory check |
| `--verify-live-inventory` | Prove the dashboard matches the live inventory, each route exactly once |
| `--audit-boot` | Second, independent enumeration: reports `gaps` and `errors` |
| `--help` | Every command |

Commands that change startup state need administrator rights for machine-wide entries.

## Build, test, deploy

Needs Rust and either the MSVC Build Tools with a Windows SDK, or a MinGW-w64 toolchain on `PATH`.

```powershell
.\scripts\build.ps1             # build, test, deploy to build\, relaunch, run the live gates
.\scripts\build.ps1 -StageOnly  # build and test only; stop the resident app first
```

```powershell
.\scripts\test.ps1 -TestAppPath .\build\MichStartupMaster.exe   # safe suite, read-only or isolated
.\Stop-MichStartupMaster.ps1                                    # stop the resident app
```

## Layout

```text
build\MichStartupMaster.exe    the deployed app
rust\                          source: 7 crates, see rust\README-RUST.md
scripts\build.ps1              build, test and guarded deploy
scripts\test.ps1               test suite
Stop-MichStartupMaster.ps1     graceful stop
DESIGN.md                      UI design system
docs\spec-rust\                behaviour contract the code refers to
```

Your settings and the entries you disabled live in `%LOCALAPPDATA%\MichStartupMaster`. Deleting that folder loses the backups of disabled entries.

## License

[MIT](LICENSE) © Michael (Michaelunkai)
