// Copyright (c) 2026 Sudesh
// SPDX-License-Identifier: MIT

use crate::models::{
    OperationKind, PackageDetails, WingetExportFile, WingetExportPackage, WingetExportSource,
    WingetOptions, WingetPackage, WingetSourceDetails,
};
use crate::parser::{clean_winget_line, parse_winget_show, parse_winget_table};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Messages sent from background winget worker threads back to the egui UI thread.
#[derive(Debug)]
pub enum WorkerEvent {
    InstalledLoaded {
        packages: Vec<WingetPackage>,
        updates: Vec<WingetPackage>,
        winget_version: Option<String>,
        error: Option<String>,
    },
    SearchLoaded {
        query: String,
        packages: Vec<WingetPackage>,
        error: Option<String>,
    },
    DetailsLoaded {
        id: String,
        details: Result<Box<PackageDetails>, String>,
    },
    JobStarted {
        job_id: u64,
    },
    JobOutput {
        job_id: u64,
        line: String,
    },
    JobFinished {
        job_id: u64,
        success: bool,
        cancelled: bool,
        exit_code: Option<i32>,
    },
}

/// Shared handle to inspect or terminate a running background winget process tree.
#[derive(Debug, Clone, Default)]
pub struct JobControl {
    pid: Arc<AtomicU32>,
    cancelled: Arc<AtomicBool>,
}

impl JobControl {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_pid(&self, pid: u32) {
        self.pid.store(pid, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Requests cancellation and kills the entire child process tree on Windows
    /// (including any spawned OEM installer like `*.exe` or `msiexec.exe`).
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        let pid = self.pid.load(Ordering::SeqCst);
        if pid != 0 {
            kill_process_tree(pid);
        }
    }
}

fn kill_process_tree(pid: u32) {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("taskkill");
        cmd.args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        let _ = cmd.status();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status();
    }
}

/// Opens a visible Windows terminal window running the winget command interactively.
/// Useful for stubborn OEM installers (e.g. Dell/NVIDIA/driver packages) that show UAC or UI dialogs.
pub fn launch_in_terminal(kind: &OperationKind, options: &WingetOptions) -> Result<(), String> {
    let mut interactive_opts = options.clone();
    interactive_opts.silent = false;
    let cmd_preview = format_command_preview(kind, &interactive_opts);
    #[cfg(windows)]
    {
        Command::new("cmd")
            .args(["/C", "start", "WingetDeck Installer", "cmd", "/K", &cmd_preview])
            .stdin(Stdio::null())
            .spawn()
            .map_err(|e| format!("Failed to open terminal: {}", e))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err(format!("Terminal launch is only supported on Windows: {}", cmd_preview))
    }
}

fn new_winget_command(args: &[String]) -> Command {
    let mut cmd = Command::new("winget");
    cmd.args(args).stdin(Stdio::null());
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Builds the exact winget CLI arguments for a given operation and options.
pub fn build_operation_args(kind: &OperationKind, options: &WingetOptions) -> Vec<String> {
    let mut args = Vec::new();
    match kind {
        OperationKind::Install { id, .. } => {
            args.extend(["install".into(), "--id".into(), id.clone(), "--exact".into()]);
            if options.silent {
                args.push("--silent".into());
            }
            if options.force {
                args.push("--force".into());
            }
            if let Some(scope) = options.scope.arg_value() {
                args.extend(["--scope".into(), scope.into()]);
            }
            if options.accept_agreements {
                args.push("--accept-package-agreements".into());
                args.push("--accept-source-agreements".into());
            }
        }
        OperationKind::Upgrade { id, .. } => {
            args.extend(["upgrade".into(), "--id".into(), id.clone(), "--exact".into()]);
            if options.silent {
                args.push("--silent".into());
            }
            if options.force {
                args.push("--force".into());
            }
            if options.include_unknown {
                args.push("--include-unknown".into());
            }
            if let Some(scope) = options.scope.arg_value() {
                args.extend(["--scope".into(), scope.into()]);
            }
            if options.accept_agreements {
                args.push("--accept-package-agreements".into());
                args.push("--accept-source-agreements".into());
            }
        }
        OperationKind::UpgradeAll => {
            args.extend(["upgrade".into(), "--all".into()]);
            if options.silent {
                args.push("--silent".into());
            }
            if options.force {
                args.push("--force".into());
            }
            if options.include_unknown {
                args.push("--include-unknown".into());
            }
            if options.accept_agreements {
                args.push("--accept-package-agreements".into());
                args.push("--accept-source-agreements".into());
            }
        }
        OperationKind::Uninstall { id, .. } => {
            args.extend(["uninstall".into(), "--id".into(), id.clone(), "--exact".into()]);
            if options.silent {
                args.push("--silent".into());
            }
            if options.force {
                args.push("--force".into());
            }
        }
        OperationKind::ExportJson { path, .. } => {
            args.extend([
                "export".into(),
                "-o".into(),
                path.to_string_lossy().to_string(),
            ]);
            if options.include_versions_on_export {
                args.push("--include-versions".into());
            }
            if options.accept_agreements {
                args.push("--accept-source-agreements".into());
            }
        }
        OperationKind::ImportJson { path } => {
            args.extend([
                "import".into(),
                "-i".into(),
                path.to_string_lossy().to_string(),
            ]);
            if options.ignore_unavailable_on_import {
                args.push("--ignore-unavailable".into());
            }
            if options.accept_agreements {
                args.push("--accept-package-agreements".into());
                args.push("--accept-source-agreements".into());
            }
        }
    }
    args
}

pub fn format_command_preview(kind: &OperationKind, options: &WingetOptions) -> String {
    if let OperationKind::ExportJson {
        path,
        selected_ids: Some(ids),
    } = kind
    {
        return format!(
            "Export {} selected packages to {}",
            ids.len(),
            path.display()
        );
    }
    let args = build_operation_args(kind, options);
    let quoted: Vec<String> = args
        .iter()
        .map(|a| {
            if a.contains(' ') {
                format!("\"{}\"", a)
            } else {
                a.clone()
            }
        })
        .collect();
    format!("winget {}", quoted.join(" "))
}

fn run_capture(args: &[String]) -> Result<String, String> {
    let output = new_winget_command(args)
        .output()
        .map_err(|e| format!("Failed to launch winget: {}", e))?;

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();

    if output.status.success() || !stdout.trim().is_empty() {
        Ok(stdout)
    } else if !stderr.trim().is_empty() {
        Err(stderr.trim().to_string())
    } else {
        Err(format!(
            "winget exited with code {:?}",
            output.status.code()
        ))
    }
}

/// Spawns a background refresh of `winget --version`, `winget list`, and `winget upgrade`.
pub fn spawn_refresh_installed(
    include_unknown: bool,
    tx: Sender<WorkerEvent>,
    ctx: egui::Context,
) {
    thread::spawn(move || {
        let winget_version = run_capture(&["--version".into()])
            .ok()
            .map(|s| clean_winget_line(s.trim()));

        let list_args = vec!["list".into(), "--accept-source-agreements".into()];
        let list_res = run_capture(&list_args);

        let mut upgrade_args = vec!["upgrade".into(), "--accept-source-agreements".into()];
        if include_unknown {
            upgrade_args.push("--include-unknown".into());
        }
        let upgrade_res = run_capture(&upgrade_args);

        match list_res {
            Ok(list_stdout) => {
                let mut packages = parse_winget_table(&list_stdout, "");
                let updates = match upgrade_res {
                    Ok(up_stdout) => parse_winget_table(&up_stdout, "winget"),
                    Err(_) => Vec::new(),
                };

                // Merge upgrade availability into installed packages so both tabs agree
                let upgrade_map: HashMap<String, String> = updates
                    .iter()
                    .filter_map(|u| {
                        u.available_version
                            .clone()
                            .map(|avail| (u.id.to_lowercase(), avail))
                    })
                    .collect();

                for pkg in &mut packages {
                    if let Some(avail) = upgrade_map.get(&pkg.id.to_lowercase()) {
                        pkg.available_version = Some(avail.clone());
                    }
                }

                // If `winget upgrade` returned empty but `winget list` itself reported Available versions,
                // synthesize the updates list from installed packages.
                let final_updates = if updates.is_empty() {
                    packages
                        .iter()
                        .filter(|p| p.has_update())
                        .cloned()
                        .collect()
                } else {
                    updates
                };

                let _ = tx.send(WorkerEvent::InstalledLoaded {
                    packages,
                    updates: final_updates,
                    winget_version,
                    error: None,
                });
            }
            Err(err) => {
                let _ = tx.send(WorkerEvent::InstalledLoaded {
                    packages: Vec::new(),
                    updates: Vec::new(),
                    winget_version,
                    error: Some(err),
                });
            }
        }
        ctx.request_repaint();
    });
}

/// Spawns a background `winget search <query>` call.
pub fn spawn_search(query: String, tx: Sender<WorkerEvent>, ctx: egui::Context) {
    thread::spawn(move || {
        let args = vec![
            "search".into(),
            query.clone(),
            "--accept-source-agreements".into(),
        ];
        match run_capture(&args) {
            Ok(stdout) => {
                let packages = parse_winget_table(&stdout, "winget");
                let _ = tx.send(WorkerEvent::SearchLoaded {
                    query,
                    packages,
                    error: None,
                });
            }
            Err(err) => {
                let _ = tx.send(WorkerEvent::SearchLoaded {
                    query,
                    packages: Vec::new(),
                    error: Some(err),
                });
            }
        }
        ctx.request_repaint();
    });
}

/// Spawns a background `winget show --id <id> --exact` call.
pub fn spawn_show_details(id: String, tx: Sender<WorkerEvent>, ctx: egui::Context) {
    thread::spawn(move || {
        let args = vec![
            "show".into(),
            "--id".into(),
            id.clone(),
            "--exact".into(),
            "--accept-source-agreements".into(),
        ];
        let result = run_capture(&args).map(|stdout| Box::new(parse_winget_show(&id, &stdout)));
        let _ = tx.send(WorkerEvent::DetailsLoaded {
            id,
            details: result,
        });
        ctx.request_repaint();
    });
}

/// Writes a Winget v2.0 compatible JSON file directly from selected package IDs.
pub fn write_selected_export_json(
    path: &Path,
    selected: &[(String, Option<String>)],
    include_versions: bool,
) -> Result<(), String> {
    let packages: Vec<WingetExportPackage> = selected
        .iter()
        .map(|(id, version)| WingetExportPackage {
            package_identifier: id.clone(),
            version: if include_versions {
                version.clone().filter(|v| !v.trim().is_empty())
            } else {
                None
            },
        })
        .collect();

    let export = WingetExportFile {
        schema: "https://aka.ms/winget-packages.schema.2.0.json".to_string(),
        creation_date: "Generated by WingetDeck".to_string(),
        sources: vec![WingetExportSource {
            source_details: WingetSourceDetails {
                argument: "https://cdn.winget.microsoft.com/cache".to_string(),
                identifier: "Microsoft.Winget.Source_8wekyb3d8bbwe".to_string(),
                name: "winget".to_string(),
                source_type: "Microsoft.PreIndexed.Package".to_string(),
            },
            packages,
        }],
    };

    let json = serde_json::to_string_pretty(&export)
        .map_err(|e| format!("Failed to serialize export JSON: {}", e))?;
    std::fs::write(path, json).map_err(|e| format!("Failed to write {}: {}", path.display(), e))
}

/// Streams output chunks split on both `\n` and `\r` so download progress updates live.
fn stream_pipe<R: Read>(
    mut pipe: R,
    job_id: u64,
    prefix: &'static str,
    tx: Sender<WorkerEvent>,
    ctx: egui::Context,
) {
    let mut buf = [0u8; 1024];
    let mut pending: Vec<u8> = Vec::new();
    let mut last_sent = String::new();

    let flush_segment = |segment: &[u8], last_sent: &mut String| {
        if segment.is_empty() {
            return;
        }
        let raw = String::from_utf8_lossy(segment);
        let cleaned = clean_winget_line(&raw);
        let trimmed = cleaned.trim();
        // Skip single-character winget spinner ticks (`-`, `\`, `|`, `/`)
        if trimmed.is_empty()
            || matches!(trimmed, "-" | "\\" | "|" | "/")
            || trimmed == last_sent.as_str()
        {
            return;
        }
        *last_sent = trimmed.to_string();
        let line = if prefix.is_empty() {
            cleaned
        } else {
            format!("{}{}", prefix, cleaned)
        };
        let _ = tx.send(WorkerEvent::JobOutput { job_id, line });
        ctx.request_repaint();
    };

    while let Ok(n) = pipe.read(&mut buf) {
        if n == 0 {
            break;
        }
        for &b in &buf[..n] {
            if b == b'\n' || b == b'\r' {
                flush_segment(&pending, &mut last_sent);
                pending.clear();
            } else {
                pending.push(b);
            }
        }
    }
    flush_segment(&pending, &mut last_sent);
}

/// Executes a single queued mutating job on a background thread and streams live output lines.
pub fn spawn_execute_job(
    job_id: u64,
    kind: OperationKind,
    options: WingetOptions,
    control: JobControl,
    tx: Sender<WorkerEvent>,
    ctx: egui::Context,
) {
    thread::spawn(move || {
        let _ = tx.send(WorkerEvent::JobStarted { job_id });
        ctx.request_repaint();

        // Special case: exporting a curated subset of packages directly into Winget JSON v2.0 format
        if let OperationKind::ExportJson {
            path,
            selected_ids: Some(ids),
        } = &kind
        {
            let _ = tx.send(WorkerEvent::JobOutput {
                job_id,
                line: format!("Writing {} selected packages to {}...", ids.len(), path.display()),
            });
            match write_selected_export_json(path, ids, options.include_versions_on_export) {
                Ok(()) => {
                    let _ = tx.send(WorkerEvent::JobOutput {
                        job_id,
                        line: "Export completed successfully.".into(),
                    });
                    let _ = tx.send(WorkerEvent::JobFinished {
                        job_id,
                        success: true,
                        cancelled: false,
                        exit_code: Some(0),
                    });
                }
                Err(e) => {
                    let _ = tx.send(WorkerEvent::JobOutput { job_id, line: e });
                    let _ = tx.send(WorkerEvent::JobFinished {
                        job_id,
                        success: false,
                        cancelled: false,
                        exit_code: Some(1),
                    });
                }
            }
            ctx.request_repaint();
            return;
        }

        let args = build_operation_args(&kind, &options);
        let cmd_str = format_command_preview(&kind, &options);
        let _ = tx.send(WorkerEvent::JobOutput {
            job_id,
            line: format!("> {}", cmd_str),
        });
        ctx.request_repaint();

        let child_res = new_winget_command(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();

        let mut child = match child_res {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.send(WorkerEvent::JobOutput {
                    job_id,
                    line: format!("Error launching winget: {}", e),
                });
                let _ = tx.send(WorkerEvent::JobFinished {
                    job_id,
                    success: false,
                    cancelled: false,
                    exit_code: None,
                });
                ctx.request_repaint();
                return;
            }
        };

        control.set_pid(child.id());
        if control.is_cancelled() {
            control.cancel();
            let _ = child.kill();
        }

        let stdout_handle = child.stdout.take().map(|stdout| {
            let tx_out = tx.clone();
            let ctx_out = ctx.clone();
            thread::spawn(move || stream_pipe(stdout, job_id, "", tx_out, ctx_out))
        });

        let stderr_handle = child.stderr.take().map(|stderr| {
            let tx_err = tx.clone();
            let ctx_err = ctx.clone();
            thread::spawn(move || stream_pipe(stderr, job_id, "[stderr] ", tx_err, ctx_err))
        });

        let status = child.wait();
        if let Some(h) = stdout_handle {
            let _ = h.join();
        }
        if let Some(h) = stderr_handle {
            let _ = h.join();
        }

        if control.is_cancelled() {
            let _ = tx.send(WorkerEvent::JobOutput {
                job_id,
                line: "Cancelled by user (process tree terminated).".into(),
            });
            let _ = tx.send(WorkerEvent::JobFinished {
                job_id,
                success: false,
                cancelled: true,
                exit_code: None,
            });
            ctx.request_repaint();
            return;
        }

        match status {
            Ok(exit) => {
                let code = exit.code();
                let success = exit.success();
                let _ = tx.send(WorkerEvent::JobOutput {
                    job_id,
                    line: if success {
                        "Completed successfully (exit code 0).".into()
                    } else {
                        format!("Finished with exit code {:?}.", code)
                    },
                });
                let _ = tx.send(WorkerEvent::JobFinished {
                    job_id,
                    success,
                    cancelled: false,
                    exit_code: code,
                });
            }
            Err(e) => {
                let _ = tx.send(WorkerEvent::JobOutput {
                    job_id,
                    line: format!("Process wait error: {}", e),
                });
                let _ = tx.send(WorkerEvent::JobFinished {
                    job_id,
                    success: false,
                    cancelled: false,
                    exit_code: None,
                });
            }
        }
        ctx.request_repaint();
    });
}

/// Generates realistic sample packages for demo/preview mode when winget is unavailable.
pub fn sample_packages() -> (Vec<WingetPackage>, Vec<WingetPackage>) {
    let installed = vec![
        WingetPackage {
            name: "Visual Studio Code".into(),
            id: "Microsoft.VisualStudioCode".into(),
            version: "1.95.2".into(),
            available_version: Some("1.96.4".into()),
            source: "winget".into(),
        },
        WingetPackage {
            name: "Windows Terminal".into(),
            id: "Microsoft.WindowsTerminal".into(),
            version: "1.21.2911.0".into(),
            available_version: None,
            source: "msstore".into(),
        },
        WingetPackage {
            name: "Microsoft PowerToys".into(),
            id: "Microsoft.PowerToys".into(),
            version: "0.85.1".into(),
            available_version: Some("0.86.0".into()),
            source: "winget".into(),
        },
        WingetPackage {
            name: "Git".into(),
            id: "Git.Git".into(),
            version: "2.47.0".into(),
            available_version: Some("2.47.1".into()),
            source: "winget".into(),
        },
        WingetPackage {
            name: "Rustup".into(),
            id: "Rustlang.Rustup".into(),
            version: "1.27.1".into(),
            available_version: Some("1.28.0".into()),
            source: "winget".into(),
        },
        WingetPackage {
            name: "7-Zip".into(),
            id: "7zip.7zip".into(),
            version: "24.08".into(),
            available_version: None,
            source: "winget".into(),
        },
        WingetPackage {
            name: "Google Chrome".into(),
            id: "Google.Chrome".into(),
            version: "131.0.6778.86".into(),
            available_version: Some("131.0.6778.109".into()),
            source: "winget".into(),
        },
        WingetPackage {
            name: "Mozilla Firefox".into(),
            id: "Mozilla.Firefox".into(),
            version: "133.0".into(),
            available_version: None,
            source: "winget".into(),
        },
        WingetPackage {
            name: "PowerShell".into(),
            id: "Microsoft.PowerShell".into(),
            version: "7.4.6.0".into(),
            available_version: None,
            source: "winget".into(),
        },
        WingetPackage {
            name: "VLC media player".into(),
            id: "VideoLAN.VLC".into(),
            version: "3.0.21".into(),
            available_version: None,
            source: "winget".into(),
        },
        WingetPackage {
            name: "Spotify".into(),
            id: "Spotify.Spotify".into(),
            version: "1.2.48".into(),
            available_version: Some("1.2.52".into()),
            source: "msstore".into(),
        },
        WingetPackage {
            name: "Everything".into(),
            id: "voidtools.Everything".into(),
            version: "1.4.1.1026".into(),
            available_version: None,
            source: "winget".into(),
        },
        WingetPackage {
            name: "Obsidian".into(),
            id: "Obsidian.Obsidian".into(),
            version: "1.7.4".into(),
            available_version: Some("1.7.7".into()),
            source: "winget".into(),
        },
        WingetPackage {
            name: "Windows App SDK Runtime".into(),
            id: "ARP\\Machine\\X64\\WinAppSDK".into(),
            version: "1.6.2".into(),
            available_version: None,
            source: "".into(),
        },
    ];

    let updates = installed
        .iter()
        .filter(|p| p.has_update())
        .cloned()
        .collect();
    (installed, updates)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::InstallScope;
    use std::path::PathBuf;

    #[test]
    fn builds_install_args_with_options() {
        let opts = WingetOptions {
            silent: true,
            force: true,
            scope: InstallScope::Machine,
            accept_agreements: true,
            ..Default::default()
        };
        let args = build_operation_args(
            &OperationKind::Install {
                id: "Git.Git".into(),
                name: "Git".into(),
            },
            &opts,
        );
        assert_eq!(
            args,
            vec![
                "install",
                "--id",
                "Git.Git",
                "--exact",
                "--silent",
                "--force",
                "--scope",
                "machine",
                "--accept-package-agreements",
                "--accept-source-agreements",
            ]
        );
    }

    #[test]
    fn builds_uninstall_without_invalid_agreement_flags() {
        let opts = WingetOptions::default();
        let args = build_operation_args(
            &OperationKind::Uninstall {
                id: "7zip.7zip".into(),
                name: "7-Zip".into(),
            },
            &opts,
        );
        assert!(!args.contains(&"--accept-source-agreements".to_string()));
        assert!(!args.contains(&"--accept-package-agreements".to_string()));
        assert_eq!(args, vec!["uninstall", "--id", "7zip.7zip", "--exact", "--silent"]);
    }

    #[test]
    fn builds_upgrade_all_and_export_import_args() {
        let opts = WingetOptions {
            include_unknown: true,
            ..Default::default()
        };
        let up_args = build_operation_args(&OperationKind::UpgradeAll, &opts);
        assert!(up_args.contains(&"--all".to_string()));
        assert!(up_args.contains(&"--include-unknown".to_string()));

        let exp_args = build_operation_args(
            &OperationKind::ExportJson {
                path: PathBuf::from("C:\\temp\\pkgs.json"),
                selected_ids: None,
            },
            &opts,
        );
        assert!(exp_args.contains(&"export".to_string()));
        assert!(exp_args.contains(&"--include-versions".to_string()));

        let imp_args = build_operation_args(
            &OperationKind::ImportJson {
                path: PathBuf::from("C:\\temp\\pkgs.json"),
            },
            &opts,
        );
        assert!(imp_args.contains(&"import".to_string()));
        assert!(imp_args.contains(&"--ignore-unavailable".to_string()));
    }
}
