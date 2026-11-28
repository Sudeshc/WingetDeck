// Copyright (c) 2026 Sudesh
// SPDX-License-Identifier: MIT

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Instant;

/// Represents a package returned by `winget list`, `winget upgrade`, or `winget search`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WingetPackage {
    pub name: String,
    pub id: String,
    pub version: String,
    pub available_version: Option<String>,
    pub source: String,
}

impl WingetPackage {
    pub fn has_update(&self) -> bool {
        self.available_version
            .as_deref()
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false)
    }

    pub fn display_source(&self) -> &str {
        if self.source.trim().is_empty() {
            "local"
        } else {
            self.source.trim()
        }
    }

    /// Derives a human-friendly vendor/namespace prefix from a Winget ID (e.g., "Microsoft.PowerToys" -> "Microsoft").
    pub fn namespace(&self) -> String {
        if let Some((prefix, _)) = self.id.split_once('.') {
            if !prefix.is_empty() && !prefix.starts_with('{') && !prefix.starts_with("ARP\\") && !prefix.starts_with("MSIX\\") {
                return prefix.to_string();
            }
        }
        if self.id.starts_with("ARP\\") {
            return "Windows Registry (ARP)".to_string();
        }
        if self.id.starts_with("MSIX\\") {
            return "Microsoft Store (MSIX)".to_string();
        }
        "Other".to_string()
    }
}

/// Detailed metadata returned by `winget show --id <id> --exact`.
#[derive(Debug, Clone, Default)]
pub struct PackageDetails {
    pub id: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub publisher_url: String,
    pub description: String,
    pub homepage: String,
    pub license: String,
    pub license_url: String,
    pub release_date: String,
    pub installer_type: String,
    pub installer_url: String,
    pub tags: Vec<String>,
    pub raw_output: String,
}

/// Scope flag for winget install/upgrade operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallScope {
    Default,
    User,
    Machine,
}

impl InstallScope {
    pub fn label(self) -> &'static str {
        match self {
            InstallScope::Default => "Default",
            InstallScope::User => "User",
            InstallScope::Machine => "Machine (All Users)",
        }
    }

    pub fn arg_value(self) -> Option<&'static str> {
        match self {
            InstallScope::Default => None,
            InstallScope::User => Some("user"),
            InstallScope::Machine => Some("machine"),
        }
    }
}

/// User-configurable options applied to winget commands.
#[derive(Debug, Clone)]
pub struct WingetOptions {
    pub silent: bool,
    pub force: bool,
    pub include_unknown: bool,
    pub accept_agreements: bool,
    pub include_versions_on_export: bool,
    pub ignore_unavailable_on_import: bool,
    pub scope: InstallScope,
}

impl Default for WingetOptions {
    fn default() -> Self {
        Self {
            silent: true,
            force: false,
            include_unknown: false,
            accept_agreements: true,
            include_versions_on_export: true,
            ignore_unavailable_on_import: true,
            scope: InstallScope::Default,
        }
    }
}

/// Navigation sections in the Windows 11 NavigationView sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavTab {
    Overview,
    Installed,
    Updates,
    Discover,
    Queue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    Name,
    Id,
    Version,
    Available,
    Source,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstalledFilter {
    All,
    UpdatableOnly,
    UpToDateOnly,
    WingetSource,
    StoreOrOther,
}

impl InstalledFilter {
    pub fn label(self) -> &'static str {
        match self {
            InstalledFilter::All => "All",
            InstalledFilter::UpdatableOnly => "Updates Available",
            InstalledFilter::UpToDateOnly => "Up to Date",
            InstalledFilter::WingetSource => "winget",
            InstalledFilter::StoreOrOther => "Store / Local",
        }
    }
}

/// Represents a queued or running mutating winget operation.
#[derive(Debug, Clone)]
pub enum OperationKind {
    Install {
        id: String,
        name: String,
    },
    Upgrade {
        id: String,
        name: String,
    },
    UpgradeAll,
    Uninstall {
        id: String,
        name: String,
    },
    ExportJson {
        path: PathBuf,
        selected_ids: Option<Vec<(String, Option<String>)>>,
    },
    ImportJson {
        path: PathBuf,
    },
}

impl OperationKind {
    pub fn title(&self) -> String {
        match self {
            OperationKind::Install { name, id } => format!("Install {} ({})", name, id),
            OperationKind::Upgrade { name, id } => format!("Update {} ({})", name, id),
            OperationKind::UpgradeAll => "Update All Packages".to_string(),
            OperationKind::Uninstall { name, id } => format!("Uninstall {} ({})", name, id),
            OperationKind::ExportJson { path, selected_ids } => {
                let scope = match selected_ids {
                    Some(ids) => format!("{} selected", ids.len()),
                    None => "all installed".to_string(),
                };
                format!(
                    "Export JSON ({}) -> {}",
                    scope,
                    path.file_name().and_then(|n| n.to_str()).unwrap_or("export.json")
                )
            }
            OperationKind::ImportJson { path } => format!(
                "Import JSON <- {}",
                path.file_name().and_then(|n| n.to_str()).unwrap_or("import.json")
            ),
        }
    }

    pub fn mutates_installed(&self) -> bool {
        !matches!(self, OperationKind::ExportJson { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone)]
pub struct OperationJob {
    pub job_id: u64,
    pub kind: OperationKind,
    pub options: WingetOptions,
    pub status: JobStatus,
    pub command_preview: String,
    pub exit_code: Option<i32>,
    pub output_lines: Vec<String>,
    pub started_at: Option<Instant>,
    pub finished_at: Option<Instant>,
    pub last_output_at: Option<Instant>,
}

impl OperationJob {
    pub fn elapsed_secs(&self) -> Option<u64> {
        let start = self.started_at?;
        let end = self.finished_at.unwrap_or_else(Instant::now);
        Some(end.saturating_duration_since(start).as_secs())
    }

    pub fn elapsed_display(&self) -> Option<String> {
        let secs = self.elapsed_secs()?;
        Some(format!("{:02}:{:02}", secs / 60, secs % 60))
    }

    pub fn idle_secs(&self) -> u64 {
        if self.status != JobStatus::Running {
            return 0;
        }
        let anchor = self.last_output_at.or(self.started_at);
        anchor
            .map(|t| Instant::now().saturating_duration_since(t).as_secs())
            .unwrap_or(0)
    }
}

/// Official Winget Export/Import JSON v2.0 compatible schema.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WingetExportFile {
    #[serde(rename = "$schema", default = "default_winget_schema")]
    pub schema: String,
    #[serde(rename = "CreationDate", default)]
    pub creation_date: String,
    #[serde(rename = "Sources", default)]
    pub sources: Vec<WingetExportSource>,
}

fn default_winget_schema() -> String {
    "https://aka.ms/winget-packages.schema.2.0.json".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WingetExportSource {
    #[serde(rename = "SourceDetails")]
    pub source_details: WingetSourceDetails,
    #[serde(rename = "Packages", default)]
    pub packages: Vec<WingetExportPackage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WingetSourceDetails {
    #[serde(rename = "Argument", default)]
    pub argument: String,
    #[serde(rename = "Identifier", default)]
    pub identifier: String,
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(rename = "Type", default)]
    pub source_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WingetExportPackage {
    #[serde(rename = "PackageIdentifier")]
    pub package_identifier: String,
    #[serde(rename = "Version", skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// Preview state when importing a Winget JSON file so the user can review/select packages.
#[derive(Debug, Clone)]
pub struct ImportPreview {
    pub path: PathBuf,
    pub packages: Vec<WingetExportPackage>,
    pub selected_ids: BTreeSet<String>,
}
