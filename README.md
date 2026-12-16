# Mich Startup Master 3.0.0

Mich Startup Master is a native Windows 11 control center for seeing and managing what starts with Windows. Version 2.3 separates two questions that startup tools often blur together:

- **State:** should this registration run at boot/sign-in?
- **Mode:** should the app open a normal window, or start quietly and stay available in the system tray?

The default view is **All routes**: every discovered Windows startup registration is visible immediately, exactly once per registration. Opening the dashboard from its tray icon or using **Clear filters** also resets to that complete route-level view and clears stale search/drill-down state. **Apps** is an optional summary view; it groups exact routes by a proven installed-product path owner or the real executable behind a launcher, includes app-owned automatic services such as Logitech G HUB's updater, and can enable or disable every matching route for one app in a single rollback-safe transaction. Display-name similarity is never treated as ownership evidence.

## What changed in 2.10.2

- Force-disable: registry Run, task, startup-folder, service and Active Setup disables now verify the physical result and roll back on failure; Run values, tasks and folder items are also guarded so boot reconciliation re-disables them if re-created.

## What changed in 3.2.0
- Simple CLI verbs on the exe: `starts` lists EVERY startup registration on every surface (grouped, enabled/disabled, location, command, duplicates removed incl. 32/64-bit registry views); `start <path|name> [args]` adds a permanent silent/tray logon start, verified by read-back; `rm <name|path|id>` force-removes exactly that app from boot, Task Scheduler and leftovers (precise match, refuses ambiguity and protected watchdog/sshd/Tailscale/pc-mcp entries, backed up and restorable).
- New scan surfaces: Microsoft Office add-ins (all Office apps, HKCU+HKLM, both registry views, LoadBehavior state) and per-user COM class registrations (HKCU CLSID InProcServer32, the COM-hijack surface, flagging overrides of machine classes).
- `--set-enabled` now retries one fresh rescan before declaring failure, so a lagging Task COM/registry view no longer reports a successful toggle as failed.

## What changed in 3.1.2
- The row hover and the entry line now show the real program behind a Quiet (tray) launcher instead of the raw `--tray-run <base64>` payload (for example handy shows `F:\backup\windowsapps\installed\handy\handy.exe`), and the hover lists the full schedule that the chip clips.
- Failure messages stay on screen for 20 seconds (the follow-up refresh used to replace them at once) and the full text, including the `Cause:` part, is one hover away on the status bar.
- `scripts/build-rust.ps1` falls back to the windows-gnu (MinGW) toolchain when the Windows SDK is not installed; `scripts/test.ps1` ignores dead `LIB` entries so the safe suite runs without the removed Visual Studio Build Tools.

## What changed in 3.1.1
- Fixed packaged (Store/MSIX) startup tasks such as WhatsApp: the package family name lost its underscore (`Name_PublisherId`), so the app read and wrote a non-existent AppModel State key. Those apps showed as enabled while Windows had them disabled, and Disable failed with an error. State now reads/writes the real key Windows Settings uses.
- Duplicate-name rows no longer show internal identities such as `approval:startupapproval|VXNlcg==...`; they show the source and the registry/file name instead.

- The quiet-tray audit now recognizes Tauri/tao tray icons (the `tray_icon_app` window class), so apps such as handy are no longer reported as missing an icon.

## What changed in 3.0.0
- Complete rewrite of the entire app in Rust (7 crates), replacing the previous C#/WinForms stack.
- Single native 3.2 MB executable replaces the ~39 MB .NET build; no runtime or SDK required at runtime.
- Startup inventory compatible with 2.10.1: same 31+ surfaces, same state stores, same CLI receipts.
- One-click enable/disable with transactional rollback unchanged from prior versions.
- Real-time registry/folder/task-catalog watchers with 1-second coalesce instead of polling.
- Boot audit independent enumerators report gaps = 0 across every discovered surface.
- Full safe suite passes all 21 tests against the new binary.
- Faster full verify gate completes in seconds while proving the same search contract.
- Same deploy path (`build\MichStartupMaster.exe`); the logon task keeps working without change.

## What changed in 2.7.1

- **Packaged rows verify as Enabled/Disabled.** 2.7 read the AppModel State correctly but the truth-evidence layer still stamped every Packaged Startup Task row "Unknown / Needs verification", pushing WhatsApp into Attention instead of the Enabled count. The layer now verifies packaged rows from the same fresh State read.
- **Newest-added-first is the real launch order.** The dashboard forced a Status column sort on startup, so the newest-first standing order never appeared. The launch sort is now newest-added-first; a column sort begins only when the user picks one.
- **Friendly packaged names.** Rows use the package repository's resolved DisplayName ("WhatsApp") instead of the raw family!task identity when the manifest name is an ms-resource string.

## What changed in 2.7

- **Packaged task state is now read from the real OS authority.** Explorer's `StartupApproved\StartupTasks` key often does not exist at all, and 2.6 then fell back to the manifest default, marked the row `ExternalAuthority`, and left it permanently non-toggleable — WhatsApp-class apps appeared with the wrong enabled state and could not be enabled or disabled from the app. The scan now reads `HKCU\...\AppModel\SystemAppData\<family>\<task>\State` (the exact value Windows Settings and Task Manager write): State 2 shows as enabled, 0/1 as disabled, and the row is always user-toggleable. Only policy-controlled states (3/4) stay blocked, with the reason shown. Toggling writes that same State value and verifies it after writing.
- **Packaged surfaces are watched in real time.** The change monitor now watches `AppModel\SystemAppData` and `AppModel\Repository\Packages` under HKCU, so a packaged app that enables or adds its startup task (or a package that installs one) refreshes the view immediately instead of waiting for the next poll.

## What changed in 2.6

- **Packaged startup tasks can no longer be missed.** Windows denies existence probes (attribute queries) on files under `C:\Program Files\WindowsApps`, so `File.Exists` reported false for every installed package manifest and the scan silently skipped every packaged StartupTask — WhatsApp, OpenAI Codex, Windows Terminal, the Xbox app and any other Store or MSIX app that registers `windows.startupTask`. The scan now hands every registered package to a direct-open reader: a manifest that exists is always read, a genuinely absent manifest is skipped without noise, and any other read failure still surfaces as an error row so a gap is never silent.
- **Newest-added-first everywhere.** Every completed scan records the first moment each startup identity was observed into a persistent first-seen store (`startup-first-seen.tsv`). All views — Apps, Enabled, Disabled, and search results — lead with the most recently added item (WhatsApp, Codex, ChatGPT-class additions appear at the top the moment they are installed), with the previous name ordering as a stable tiebreaker. Recorded timestamps are never rewritten, and an explicit column sort still takes precedence.

- **Tray audit recognizes native NotifyIcon hosts.** Process Lasso's tray icon window (`*_Notification_Class`) was invisible to the quiet-coverage audit, falsely reporting a running tray app as having no tray host. The audit now accepts native `*_Notification_Class` tray hosts, so the boot gate reports the truth instead of a false gap.

## What changed in 2.5

- **Change-triggered live refresh.** The resident process now watches the registry surfaces it scans (HKCU/HKLM Run, RunOnce, RunServices, policy Run, Winlogon, Environment, and StartupApproved metadata in both registry views), both Startup folders, and the Task Scheduler catalog with native change notifications. An external edit raises one coalesced re-scan within about a second, so the dashboard reflects a startup change made by any program the moment it happens instead of waiting for the 15-second background poll, which remains as a safety net for surfaces without OS notifications (services, drivers, WMI consumers). A change that lands while a scan is already running is never dropped: it is replayed as soon as the in-flight scan completes.
- **A disabled route that exists live again is live.** When a physical registration that was previously disabled through the app reappears (a vendor installer or updater re-created it), the scan retires the stale disabled record instead of showing the same value twice — once enabled and once disabled. The live registration is always what the dashboard shows, so nothing that will actually run at boot can ever display as disabled.
- **Disable/Enable at boot works directly on every app row.** A Windows `Win32_StartupCommand` entry that mirrors an authoritative route in the same application group (for example Ollama: one `Win32_StartupCommand` projection plus the real Startup-folder shortcut) is a mirror with no independent existence: it no longer blocks the app-level state action, is never itself written to, and follows its authoritative twin automatically. The button counts and mutates exactly the authoritative routes. A mirror whose authoritative registration is not enumerable still fails closed, and routes owned by an external authority always block with their reason.
- **`--verify-live-inventory` matches the shipped dashboard.** The release gate now proves the contract the app actually ships: every application-class route renders exactly once in the default **Apps** view (as its own row or inside its proven application group), every enabled route renders exactly once on the **Enabled** view, every not-enabled route renders exactly once on the **Disabled** view, and every route is findable by searching its own displayed name on a view where it lives.

## What changed in 2.2

- Responsive, high-DPI WinForms UI with a compact header, search, four focused filters, contextual actions, keyboard access, accessible names, and explicit loading/empty/error states.
- Separate **Enabled/Disabled** and **Window/Quiet (tray)** columns and controls.
- Click any inventory column header to sort by its displayed value; click it again to reverse. The first **Status** click places all enabled entries first. Keyboard and screen-reader users can use **Sort by** (`Alt+S`) and the adjacent direction button for the same six sort choices and an announced result.
- **Refresh is read-only.** Repair and protection are explicit Tools actions.
- Exact repeated adds reuse one canonical managed route. The complete inspect/choose/write operation is protected by one cross-process transaction, so simultaneous adds also converge on one route. The boot agent transactionally retires exact duplicates and disabled `Launcher`/`Launch` aliases, including their saved quiet/enabled intent, so they cannot reappear after reboot.
- The **Apps** tab exposes **Disable all** and **Enable all** for an app with multiple routes. Every route is authorized before the first write; if any route fails, all earlier routes and intent stores are restored.
- The tray process preloads the complete inventory before its window is opened. During later read-only refreshes, the last verified snapshot remains searchable and the four view tabs remain usable; all state-changing actions stay locked until the replacement scan finishes.
- Script-backed startup applications retain the identity of their script or owning Codex project instead of being mislabeled as PowerShell, `cmd.exe`, AutoHotkey, or a temporary child executable. All routes below `%LOCALAPPDATA%\Codex\GameAutoInstall` therefore appear together as **Game Auto Install**, while the direct qBittorrent client remains a separate **qBittorrent** app.
- Script-hosted startup routes (`wscript`, `cscript`, PowerShell, cmd, and Python) resolve bounded, literal executable payloads instead of being grouped under the generic host. Multi-path fallback wrappers use exact live-process correlation to select the active executable while retaining one physical registration and one mutation.
- A disabled registration whose exact payload is still running is shown as **Disabled · running now**, keeping current runtime observation separate from next-boot configuration.
- StartupApproved metadata is overlaid on its real registry/Startup-folder/Windows startup-command row instead of appearing as a contradictory duplicate. An enabled approval is never hidden even when Windows withholds its launch command.
- An independent boot audit checks the displayed inventory against separate Windows enumerators.
- State stores use cross-process locking and atomic replacement.
- One canonical logon task starts the hidden agent. Legacy app-owned Startup-folder launchers are retired, not retained as a second route.
- Quiet startup no longer contains the old 60-second re-hide guard.

## Startup coverage

The inventory covers the Windows startup surfaces used by this project, including:

- Registry Run, RunOnce, RunOnceEx, RunServices, policy, loaded-user, and 32/64-bit views
- Windows `Win32_StartupCommand` fallback entries, read in a timeout-isolated worker and deduplicated against native routes, including exact PATH-resolved commands such as `wscript.exe` (this covers launchers such as Logitech G HUB that Windows reports even when its Run value is not enumerable)
- Per-user and common Startup folders
- Boot and logon scheduled tasks
- Automatic services and boot/system/automatic drivers
- Winlogon values, Active Setup, AppInit DLLs, and AppCert DLLs
- Winlogon notification DLLs, image-launch interceptors, Known DLLs, network providers, 32/64-bit Winsock catalogs, print monitors, and media codecs
- BootExecute/Session Manager and LSA startup packages
- Group Policy startup/logon scripts
- Executable WMI event consumers
- Explorer startup extensions, shell hooks/icon overlays, and Internet Explorer add-ons (including Browser Helper Objects, toolbars, search hooks, and extensions)
- Packaged application StartupTasks

`--audit-boot` performs a second enumeration and reports `gaps` and provider `errors`. Quiet coverage separately reports expected apps, running apps, findings, and uncertain tray detection. A clean result requires independent enumeration, `gaps=0`, `errors=0`, `apps=running`, `findings=0`, and `uncertain=0`.

`--verify-live-inventory` is the release check for the visible dashboard: it scans Windows, renders the default **Apps** view, and fails if any discovered route is not rendered exactly once (as its own row or inside its proven application group), is duplicated across rows, is contradicted by an enabled/disabled or scope conflict, cannot be found by searching its own displayed name or human app name, is missing from the Enabled view, is contradicted by the independent boot audit, or a running launcher payload does not correlate to the application identity shown in **Apps**. A route whose physical registration was previously disabled through the app but exists live again is treated as live: the stale disabled record retires instead of showing one value twice. The live gate additionally proves Logitech/LGHUB visibility, Game Auto Install project ownership, direct qBittorrent ownership, and rejects any script application that is still grouped under its interpreter or child payload.

Inventory never synchronously probes file metadata on a removable, network, or other non-system volume. Those routes remain visible with their full configured command; task availability is reported as **Unknown** until the storage is responsive instead of freezing the dashboard or declaring the app missing.

System extension and catalog routes are displayed as read-only until their format has a dedicated reversible mutation handler. This prevents a dangerous "disable" action from corrupting a boot-critical registration while still making its configured module/path visible.

## Quiet (tray) mode

Quiet mode means the app is ready after sign-in without presenting its normal GUI.

- When an app has a known native tray launch mode, Mich Startup Master uses it directly.
- OpenSpeedy is normalized to `Speedy.exe --minimize-to-tray`; legacy nested VBS launch chains are removed from the managed route.
- OpenAI.Codex's `Codex.exe` launcher alias is normalized to the MSIX manifest entry `ChatGPT.exe`, so quiet startup attaches to the single native tray host instead of creating a second launcher/icon.
- For other apps, the fallback hides only the first startup window batch, and each handle at most once.
- A window opened manually later is never re-hidden.
- If the app has no usable native tray entry, a single app-named Startup Master tray controller provides **Open** and **Exit**.
- Clicking Open while the target is still starting waits for/restores its window; it does not launch a duplicate merely because the window is not ready yet.
- A short-lived `FooLauncher.exe` handoff is followed only to the deterministic `CustomRuntime\Foo.exe`, `Runtime\Foo.exe`, or sibling `Foo.exe` payload. If that payload is already running, the controller attaches to it instead of invoking the launcher again, and any fallback tray icon comes from the real payload.
- Process lineage is event-backed, follows fast multi-hop script launchers, and qualifies process generations so a reused PID cannot control an unrelated process.

Managed startup identity is fail-closed: one exact target-and-arguments route has one canonical task. A sole enabled `Foo` route also retires a disabled `FooLauncher`/`FooLaunch` alias, which prevents an old wrapper from later producing a second tray icon. Two differently configured enabled routes for the same logical slot are reported as a conflict and a new third route is refused; the app never guesses which enabled application the user meant to remove.

Native tray discovery for arbitrary third-party apps is capability-dependent. The audit reports uncertain cases instead of declaring them clean.

## Use the app

Run the portable build:

```powershell
.\build\MichStartupMaster.exe
```

The main actions are:

- **Add startup** — paste a full path (quoted paths and environment variables work) and press Enter. Any file extension, including extensionless files, is accepted; browsing is optional and the name is filled automatically. Documents and shortcuts open through their Windows default app. Window mode is the default. Files must still exist and Windows needs a suitable app to open non-executable files.
- **Enable/Disable at boot** — changes only the selected registration in **All routes**. In **Apps**, **Disable all** and **Enable all** change every matching registration for the selected app atomically.
- **Use Quiet tray / Use Window** — changes startup presentation without conflating it with enabled state.
- **Run now** — opens the selected app without changing startup configuration.
- **All routes** — shows services, drivers, logon hooks, policy scripts, and every distinct registration.
- **Mark and copy any number of routes** — use Control/Shift-click to mark exactly the rows you want, click **Select all visible** (or press `Ctrl+A`) to mark the current tab/search immediately, then press **Copy selected** (or `Ctrl+C`). **Clear selection** starts over without changing a startup setting. Startup-changing controls intentionally lock while more than one row is marked. The Tools menu also offers all-data and visible-data copy actions. Copy output is tab-separated and includes every captured route field—including configured/verified/presentation state, configured command, location, risk, evidence, ownership, mutation metadata, capabilities, and raw StartupApproved metadata—ready to paste into Notepad or Excel.

Machine-wide sources may require an elevated process because Windows protects those registrations.

### Companion tools in the portable release

The portable release ZIP also carries the companion executables used by this workspace:

- `tools\companion\MichAutoClipSyncTray.exe` — Windows/Android clipboard-sync tray entry point.
- `tools\companion\Start-MichAutoClipSync.ps1` — sync runner; it resolves the current user's Android platform-tools location and then falls back to legacy locations and `PATH`.
- `tools\thaw\Thaw.exe` — self-contained Thaw release executable.

These tools are optional; the main startup manager remains under `build\`.

### Keyboard

- `Ctrl+N`: add
- `Ctrl+F`: search
- `F5`: read-only refresh
- `Space`: enable/disable selected route
- `Ctrl+Q`: switch Window/Quiet mode
- `Enter`: edit
- `Ctrl+L`: run now
- `Shift+F10`: context menu

## Command line

| Command | Purpose |
|---|---|
| `--version` | Print the product version |
| `--list` | JSON inventory of captured startup routes |
| `--audit-boot` | Independent boot and tray coverage receipts |
| `--verify-live-inventory` | Prove the default route-level dashboard matches the live OS inventory exactly once per registration |
| `--add-startup <name> <path> [args] [normal\|tray]` | Add or reuse a managed route; default is `normal` |
| `--set-enabled <id\|location> <true\|false>` | Change one unambiguous route and verify the result |
| `--toggle-popup <id\|location>` | Switch a supported app route between Window and Quiet |
| `--register-agent` | Register and verify the one canonical logon agent |
| `--verify-agent` | Read-only verification of the canonical agent task |
| `--protect-disabled` | Explicitly protect the current disabled set |
| `--enforce-disabled` | Repair explicitly protected disabled state |
| `--enforce-quiet` | Repair managed Quiet routes |
| `--enforce-enabled` | Repair the enabled manifest |
| `--reconcile-managed-startups [prefix]` | Transactionally retire managed exact duplicates and stale disabled Launcher/Launch aliases; exits nonzero for enabled conflicts |
| `--managed-startup-dedupe-self-test` | Pure canonical-route, stale-alias, and conflict safety fixtures |
| `--bulk-disable-self-test` | Safe transactional rollback proof for app-level bulk disable |
| `--ui-preview [scale]` | Safe sample UI with system actions disabled |
| `--ui-self-test` | Layout, accessibility, grouping, and safe-preview checks |
| `--inventory-self-test` | Provider/dedupe fixture checks |
| `--state-store-self-test` | Concurrent atomic-state test |
| `--quiet-policy-probe` | One-shot window suppression contract |
| `--quiet-lineage-self-test` | Multi-hop/process-generation contract |
| `--smoke` | Read-only live inventory invariants |

## Build and test

The repository pins .NET SDK `10.0.301` in `global.json` and locks NuGet resolution in `packages.lock.json`. The build can bootstrap the pinned SDK into the ignored project-local `.dotnet` directory when existing SDKs are unhealthy.

Create and validate a stage without touching the running installation:

```powershell
.\scripts\build.ps1 -StageOnly
```

Compile a receipt-bound installer from that validated stage:

```powershell
.\scripts\build.ps1 -StageOnly -CompileInstaller
```

Run the default safe suite against a selected staged executable:

```powershell
.\scripts\test.ps1 -TestAppPath 'C:\path\to\stage\publish\MichStartupMaster.exe'
```

The default suite is read-only or isolated. Disposable service/registry/task tests are opt-in and require an elevated shell:

```powershell
.\scripts\test.ps1 -TestAppPath 'C:\path\to\stage\publish\MichStartupMaster.exe' -AllowLiveMutation
```

Do not treat fixture tests as proof of sign-in behavior. The final Quiet-mode acceptance gate is a real task launch/logon observation: no startup GUI flash, exactly one usable tray entry, and immediate manual opening. A real reboot/sign-in should be performed only with the user's approval.

## Preservation-aware deployment

Running `scripts\build.ps1` without `-StageOnly` performs a guarded deployment. Before replacing the live build it records the exact process command-line multiset and backs up the deployed files, `%LOCALAPPDATA%\MichStartupMaster` state, app-owned task XML, and app-owned shortcut registrations. It stages first, swaps only after validation, restores exact prior state on failure, and never uses a broad process-name kill.

Build receipts and rollback artifacts are under `artifacts\`; these generated directories are intentionally ignored by Git. A clean Git status is therefore not a deployment receipt.

## Project layout

```text
MichStartupMaster.csproj       .NET 10 WinForms project
global.json                    pinned SDK
packages.lock.json             locked dependency graph
src/MichStartupMaster.cs       UI, inventory, state, guards, CLI, and tray runner
assets/MichStartupMaster.ico   application icon
scripts/build.ps1              stage, provenance, rollback, and deploy workflow
scripts/test.ps1               safe default and opt-in live tests
installer/MichStartupMaster.iss receipt-bound per-user installer
build/                          current deployed portable build
```

User state lives in `%LOCALAPPDATA%\MichStartupMaster` and is preserved by build rollback and uninstall. Uninstall removes only registrations proven to belong to that installed executable.

## License

[MIT](LICENSE) © Michael (Michaelunkai)

## Startup evidence (source repair)

The State column uses fresh registration evidence. Unknown and Drifted carry reasons; a package manifest alone does not establish StartupTask authority. The Mode column reports Needs verification until startup presentation is observed. Configuring a wrapper or native tray switch does not prove quiet behavior. Task readback validates its exact action, target, managed intent and applicable trigger. Other surfaces currently remain Unknown when equivalent verification is unavailable. Refresh performs no repair.

CLI `--list` includes `startupState`, `startupReason`, `presentationState`, and `presentationReason`. Legacy `enabled` and `popup` fields describe configuration only, explicitly labeled by their evidence fields; do not use them as successful behavior receipts. `--truth-self-test` checks missing and contradictory evidence and the Codex wrapper regression, and is required by stage and safe-test gates.

Use `scripts\build.ps1 -InstallCurrentUser` to apply the guarded workflow to `%LOCALAPPDATA%\Programs\MichStartupMaster`. Its swaps stay on the installation volume; receipts and backup copies remain under project artifacts. The default still updates the portable `build` directory. A filename such as ChatGPT.exe is no longer proof of native tray capability.

## What changed in 2.8.0
- The live inventory verify gate derives its GameAutoInstall identity probes from the live routes themselves (registration names and any distributor tags actually present) instead of a hard-coded FitGirl tag, so the gate can never go stale; the receipt adds game_auto_fitgirl_required, game_auto_identity_probes and game_auto_identity_rows.
- The verify visibility probe sets the row builder filter mode directly instead of re-rendering the ListView once per query, so --verify-live-inventory completes in seconds instead of minutes while proving the same search contract.
- The quiet tray runtime now recognizes Process Lasso native NotifyIcon host windows (class containing _Notification_Class), so the controller fallback icon retires once the native icon exists: TRAY_AUDIT findings=0 and --audit-boot exits 0.
- Legacy disabled-store records are retired against live re-registered routes, task triggers with unreadable COM state stay visible instead of arguing Disabled, and enabling a stale record retires it instead of failing.
- The safe suite gained live regression gates: verify passed=true with enabled/disabled render matching under 60 seconds, smoke invalid=0 duplicate_ids=0, and boot audit gaps=0 errors=0.

## What changed in 2.8.1
- Preserved disabled routes whose original command used a bare PATH-relative executable (cmd.exe, wscript.exe and friends) can be enabled again: the launch-target resolver now resolves bare names against the system directories and PATH before the existence check, instead of failing with a rollback.

## What changed in 2.9.0
- Every fireable Task Scheduler task is now inventoried, not only boot/logon/session-triggered ones: tasks that run on time or event triggers join a dedicated "Scheduled Task (Any Trigger)" surface with their real scheduler state, searchable and individually disableable and enableable; Windows library tasks under \Microsoft carry an external-authority marker and bulk boot policy ignores the new surface.
- Manual trigger-start services (registry Start=3 with TriggerInfo, for example edgeupdatem and the NVIDIA FrameView service) join under "Service (Trigger Start)"; disabled (4) services stay out because they cannot start.
- The bare-executable enable fix now also resolves extensionless commands (powershell, wscript) through PATHEXT, so enabling preserved routes covers every command form.
- The verify gate probes findability through an order-free row builder so the every-route name probe stays well under its 60-second bar while the inventory nearly doubled.
- The independent boot audit reconciles the full task and trigger-service universe every run: sources~740, shown~930, gaps=0, errors=0.

## What changed in 2.9.1
- Disabling an autostart service or driver now sets demand start instead of hard Disabled: the service no longer consumes boot resources but remains fully usable on demand (proven live with WSLService - wsl.exe cold-started the demand service, and re-enabling restored Automatic exactly).
- The restore path accepts both the new demand-start state and legacy hard-disabled values, so older preserved records still re-enable correctly.

## What changed in 2.10.0
- Scheduled tasks with no triggers at all are inventoried as "No-trigger (on-demand)", so the row count matches Task Scheduler exactly; a task row is Enabled exactly when Task Scheduler will run it, and partially disabled triggers are spelled out in the status text instead of flipping the row to Disabled.
- Five more Autoruns-parity surfaces are read: Terminal Server startup programs, security providers, icon service libraries, print providers and URL search hooks.
- Services pulled in at boot only because an automatic service depends on them appear as read-only "Service Dependency" rows naming the parent to disable, so nothing that starts at boot is missing from the list.
- The scheduled-task readers get a 30-second budget and one automatic retry at double that budget, so a busy machine can no longer make every task disappear behind a single "Read failed" row.
- Interface polish: keyboard underlines appear only when Alt is held, the search box carries a placeholder inside a rounded frame, Sort by shows "Default order" in a dark owner-drawn list, the light block above the list scrollbar is gone, rows use hairline separators with an accent bar on the selected row, and column headers are quieter except for the sorted column.
- Running processes are never dropped from the snapshot when the machine is under load, so a tray app that is running always shows as running.
- Search stays fluid on a thousand-route inventory: a burst of keystrokes renders the list once, the quiet-mode lookup is read once per render instead of once per row, and Down moves from the search box straight into the results.
- `--verify-live-inventory` finishes in seconds instead of minutes (it indexes each view once instead of rebuilding it for every probe) and reports `search_render_ms`, the time one typed search takes over the largest live view.

## What changed in 2.10.1
- A drive that stops answering can no longer freeze the app. Process image names are read in their native form, which needs no volume I/O, and mapped back to drive letters from the device links. Every process read and every dashboard scan runs under a hard deadline. Before this, one stalled media drive stopped every scan, and with it new-item detection, until the drive came back.
- Run keys in the SYSTEM, LOCAL SERVICE and NETWORK SERVICE profiles are listed like any other profile, so entries such as the OneDrive bootstrapper in the service profiles are shown. The .DEFAULT alias of SYSTEM is no longer listed twice.
- Startup-folder entries reported by Windows under the shortcut name, or with 8.3 short paths, match their real shortcut, so they no longer show up as unexplained extra rows.
- Row names follow the registration itself: COM class names, network provider display names and the DLL that rundll32 or regsvr32 loads. Windows system files keep their exact file names (WS2_32, iyuv_32), and task folders repeated at the start of the task name are stated once.
- Media codec registrations, Internet Explorer toolbars and search hooks, Explorer shell hooks and URL search hooks now have a one-click Disable that removes only that single registry value after saving its exact data, and Enable writes it back unchanged. Entries that Windows needs to boot or sign in (known system libraries, network, print and security providers, Winsock) stay protected and say why.
- `--list` returns each route once, and the smoke gate no longer trips over a type-initialization race.
