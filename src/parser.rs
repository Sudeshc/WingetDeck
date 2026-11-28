// Copyright (c) 2026 Sudesh
// SPDX-License-Identifier: MIT

use crate::models::{PackageDetails, WingetExportFile, WingetPackage};

/// Strips ANSI escape codes (CSI sequences such as `\x1b[32m` or `\x1b[?25l`).
pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if let Some(&'[') = chars.peek() {
                chars.next();
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Normalizes a raw stdout line from winget:
/// - Strips ANSI escapes
/// - Resolves carriage returns (`\r`) used by winget's animated spinner / progress bar
pub fn clean_winget_line(raw: &str) -> String {
    let stripped = strip_ansi(raw);
    let last_segment = stripped
        .split('\r')
        .rev()
        .find(|seg| !seg.trim().is_empty())
        .unwrap_or("");
    last_segment.trim_end().to_string()
}

/// Approximate terminal column width of a character (handles CJK wide glyphs & common symbols).
fn char_display_width(c: char) -> usize {
    let cp = c as u32;
    if c.is_control() {
        return 0;
    }
    // Common CJK / Fullwidth ranges
    let is_wide = matches!(
        cp,
        0x1100..=0x115F
            | 0x2E80..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x20000..=0x3FFFD
    );
    if is_wide { 2 } else { 1 }
}

/// Finds the byte index corresponding to a target terminal display column.
/// If the column lands in the middle of a token (e.g., due to slight Unicode width drift),
/// nudges to the nearest whitespace boundary within a small window.
fn byte_index_for_col(line: &str, target_col: usize, is_first_col: bool) -> usize {
    if is_first_col || target_col == 0 {
        return 0;
    }

    let mut col = 0usize;
    let mut exact_byte = line.len();
    for (byte_idx, ch) in line.char_indices() {
        if col >= target_col {
            exact_byte = byte_idx;
            break;
        }
        col += char_display_width(ch);
    }

    if exact_byte >= line.len() {
        return line.len();
    }

    // Check if we landed cleanly at a boundary (either space at exact_byte or preceded by space)
    let before_is_space = line[..exact_byte]
        .chars()
        .next_back()
        .map(|c| c.is_whitespace())
        .unwrap_or(true);
    let at_is_space = line[exact_byte..]
        .chars()
        .next()
        .map(|c| c.is_whitespace())
        .unwrap_or(true);

    if before_is_space || at_is_space {
        return exact_byte;
    }

    // Drift recovery: search up to 4 chars left or right for a whitespace boundary
    let left_chars: Vec<(usize, char)> = line[..exact_byte].char_indices().rev().take(5).collect();
    for (idx, ch) in left_chars {
        if ch.is_whitespace() {
            return idx + ch.len_utf8();
        }
    }
    let right_chars: Vec<(usize, char)> = line[exact_byte..].char_indices().take(5).collect();
    for (offset, ch) in right_chars {
        if ch.is_whitespace() {
            return exact_byte + offset;
        }
    }

    exact_byte
}

#[derive(Debug, Clone)]
struct ColumnDef {
    name: String,
    start_col: usize,
}

fn parse_header_columns(header_line: &str) -> Vec<ColumnDef> {
    let mut cols = Vec::new();
    let mut col_pos = 0usize;
    let mut in_word = false;
    let mut word_start_col = 0usize;
    let mut current = String::new();

    for ch in header_line.chars() {
        let w = char_display_width(ch);
        if ch.is_whitespace() {
            if in_word {
                cols.push(ColumnDef {
                    name: current.trim().to_lowercase(),
                    start_col: word_start_col,
                });
                current.clear();
                in_word = false;
            }
        } else {
            if !in_word {
                word_start_col = col_pos;
                in_word = true;
            }
            current.push(ch);
        }
        col_pos += w;
    }

    if in_word && !current.trim().is_empty() {
        cols.push(ColumnDef {
            name: current.trim().to_lowercase(),
            start_col: word_start_col,
        });
    }

    cols
}

fn is_separator_line(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.len() >= 20 && trimmed.chars().all(|c| c == '-')
}

fn is_footer_or_noise_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_lowercase();
    lower.ends_with("upgrades available.")
        || lower.ends_with("upgrade available.")
        || lower.starts_with("the following packages")
        || lower.starts_with("no installed package")
        || lower.starts_with("no package found")
        || lower.contains("package(s) have version numbers that cannot be determined")
        || lower.contains("explicit targeting for upgrade")
        || lower.starts_with("using --include-unknown")
}

/// Parses tabular output from `winget list`, `winget upgrade`, or `winget search`.
pub fn parse_winget_table(output: &str, default_source: &str) -> Vec<WingetPackage> {
    let lines: Vec<String> = output.lines().map(clean_winget_line).collect();

    // Find the first separator line (`--------...`) that has a non-empty header immediately above it.
    let mut sep_idx = None;
    for i in 1..lines.len() {
        if is_separator_line(&lines[i]) && !lines[i - 1].trim().is_empty() {
            sep_idx = Some(i);
            break;
        }
    }

    let Some(sep_idx) = sep_idx else {
        return Vec::new();
    };

    let header_line = &lines[sep_idx - 1];
    let columns = parse_header_columns(header_line);
    if columns.len() < 2 {
        return Vec::new();
    }

    // Map column roles by header name with positional fallbacks for non-English locales.
    let name_idx = columns
        .iter()
        .position(|c| c.name == "name")
        .unwrap_or(0);
    let id_idx = columns
        .iter()
        .position(|c| c.name == "id")
        .unwrap_or(1);
    let version_idx = columns
        .iter()
        .position(|c| c.name == "version")
        .or(if columns.len() >= 3 { Some(2) } else { None });
    let available_idx = columns
        .iter()
        .position(|c| c.name == "available");
    let source_idx = columns
        .iter()
        .position(|c| c.name == "source");

    let mut packages = Vec::new();

    for line in &lines[(sep_idx + 1)..] {
        if is_footer_or_noise_line(line) {
            // If we encounter a secondary section (e.g., "explicit targeting"), stop before it
            // or continue cleanly if it's just a blank line.
            if line.trim().is_empty() {
                continue;
            }
            if line.to_lowercase().contains("explicit targeting")
                || line.to_lowercase().ends_with("upgrades available.")
                || line.to_lowercase().ends_with("upgrade available.")
            {
                break;
            }
            continue;
        }
        if is_separator_line(line) {
            continue;
        }

        // Compute slice byte boundaries for each column
        let mut starts: Vec<usize> = columns
            .iter()
            .enumerate()
            .map(|(idx, col)| byte_index_for_col(line, col.start_col, idx == 0))
            .collect();

        // Ensure monotonically non-decreasing slice bounds
        for i in 1..starts.len() {
            if starts[i] < starts[i - 1] {
                starts[i] = starts[i - 1];
            }
        }

        let field = |idx: usize| -> String {
            if idx >= starts.len() {
                return String::new();
            }
            let start = starts[idx].min(line.len());
            let end = if idx + 1 < starts.len() {
                starts[idx + 1].min(line.len())
            } else {
                line.len()
            };
            if start >= end {
                String::new()
            } else {
                line[start..end].trim().to_string()
            }
        };

        let name = field(name_idx);
        let id = field(id_idx);
        if id.is_empty() || id.contains("  ") || name.is_empty() {
            continue;
        }

        let version = version_idx.map(field).unwrap_or_default();
        let available_raw = available_idx.map(field).unwrap_or_default();
        let available_version = if available_raw.is_empty() {
            None
        } else {
            Some(available_raw)
        };

        let source_raw = source_idx.map(field).unwrap_or_default();
        let source = if source_raw.is_empty() {
            default_source.to_string()
        } else {
            source_raw
        };

        packages.push(WingetPackage {
            name,
            id,
            version,
            available_version,
            source,
        });
    }

    packages
}

/// Parses `winget show --id <id> --exact` output into structured `PackageDetails`.
pub fn parse_winget_show(id: &str, output: &str) -> PackageDetails {
    let mut details = PackageDetails {
        id: id.to_string(),
        raw_output: output.to_string(),
        ..Default::default()
    };

    let mut active_multiline: Option<&'static str> = None;

    for raw_line in output.lines() {
        let line = clean_winget_line(raw_line);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if let Some(rest) = trimmed.strip_prefix("Found ") {
            if let Some((name_part, _)) = rest.rsplit_once('[') {
                details.name = name_part.trim().to_string();
            } else {
                details.name = rest.trim().to_string();
            }
            active_multiline = None;
            continue;
        }

        let is_indented = raw_line.starts_with("  ") || raw_line.starts_with('\t');

        if is_indented {
            if let Some((k, v)) = trimmed.split_once(':') {
                let key = k.trim().to_lowercase();
                let val = v.trim();
                match key.as_str() {
                    "installer type" => {
                        details.installer_type = val.to_string();
                        continue;
                    }
                    "installer url" => {
                        details.installer_url = val.to_string();
                        continue;
                    }
                    "release date" => {
                        details.release_date = val.to_string();
                        continue;
                    }
                    _ => {}
                }
            }

            match active_multiline {
                Some("description") => {
                    if !details.description.is_empty() {
                        details.description.push(' ');
                    }
                    details.description.push_str(trimmed);
                }
                Some("tags") => {
                    details.tags.push(trimmed.to_string());
                }
                _ => {}
            }
            continue;
        }

        active_multiline = None;
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim().to_lowercase();
            let val = v.trim();
            match key.as_str() {
                "version" => details.version = val.to_string(),
                "publisher" => details.publisher = val.to_string(),
                "publisher url" => details.publisher_url = val.to_string(),
                "description" => {
                    details.description = val.to_string();
                    active_multiline = Some("description");
                }
                "homepage" => details.homepage = val.to_string(),
                "license" => details.license = val.to_string(),
                "license url" => details.license_url = val.to_string(),
                "release date" => details.release_date = val.to_string(),
                "tags" => {
                    if !val.is_empty() {
                        details.tags.push(val.to_string());
                    }
                    active_multiline = Some("tags");
                }
                _ => {}
            }
        }
    }

    details
}

/// Parses a Winget JSON export file (v2.0 schema) into a flat list of packages.
pub fn parse_export_json(content: &str) -> Result<WingetExportFile, String> {
    serde_json::from_str::<WingetExportFile>(content)
        .map_err(|e| format!("Invalid Winget JSON file: {}", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_winget_list_with_spinners_and_available_updates() {
        let sample = "\
\r   - \r   \\ \r   | \r   / \rName                                     Id                                      Version          Available        Source
---------------------------------------------------------------------------------------------------------------------------------
Microsoft Visual Studio Code             Microsoft.VisualStudioCode              1.95.0           1.96.2           winget
Git                                      Git.Git                                 2.47.0           2.47.1           winget
7-Zip 24.08 (x64)                        7zip.7zip                               24.08                             winget
Windows Terminal                         Microsoft.WindowsTerminal               1.21.2911.0                       msstore
Local Legacy App                         ARP\\Machine\\X64\\LegacyApp               1.0.0
";
        let pkgs = parse_winget_table(sample, "");
        assert_eq!(pkgs.len(), 5);

        assert_eq!(pkgs[0].name, "Microsoft Visual Studio Code");
        assert_eq!(pkgs[0].id, "Microsoft.VisualStudioCode");
        assert_eq!(pkgs[0].version, "1.95.0");
        assert_eq!(pkgs[0].available_version.as_deref(), Some("1.96.2"));
        assert_eq!(pkgs[0].source, "winget");

        assert_eq!(pkgs[2].id, "7zip.7zip");
        assert_eq!(pkgs[2].available_version, None);
        assert_eq!(pkgs[2].source, "winget");

        assert_eq!(pkgs[3].source, "msstore");
        assert_eq!(pkgs[4].display_source(), "local");
    }

    #[test]
    fn parses_winget_upgrade_and_ignores_footer() {
        let sample = "\
\x1b[?25l   - \rName                Id                      Version   Available  Source
------------------------------------------------------------------------
PowerToys (Preview) Microsoft.PowerToys     0.85.1    0.86.0     winget
Rustup              Rustlang.Rustup         1.27.1    1.28.0     winget
2 upgrades available.
";
        let pkgs = parse_winget_table(sample, "winget");
        assert_eq!(pkgs.len(), 2);
        assert_eq!(pkgs[0].id, "Microsoft.PowerToys");
        assert_eq!(pkgs[0].available_version.as_deref(), Some("0.86.0"));
        assert_eq!(pkgs[1].id, "Rustlang.Rustup");
    }

    #[test]
    fn parses_winget_search_with_match_column() {
        let sample = "\
Name               Id                      Version  Match               Source
------------------------------------------------------------------------------
Mozilla Firefox    Mozilla.Firefox         133.0    Moniker: firefox    winget
Firefox Nightly    Mozilla.Firefox.Nightly 135.0a1                      winget
";
        let pkgs = parse_winget_table(sample, "winget");
        assert_eq!(pkgs.len(), 2);
        assert_eq!(pkgs[0].name, "Mozilla Firefox");
        assert_eq!(pkgs[0].id, "Mozilla.Firefox");
        assert_eq!(pkgs[0].version, "133.0");
        assert_eq!(pkgs[0].source, "winget");
    }

    #[test]
    fn parses_winget_show_metadata() {
        let sample = "\
Found PowerToys (Preview) [Microsoft.PowerToys]
Version: 0.86.0
Publisher: Microsoft Corporation
Publisher Url: https://github.com/microsoft/PowerToys
Description:
  Microsoft PowerToys is a set of utilities for power users
  to tune and streamline their Windows experience.
Homepage: https://aka.ms/PowerToys
License: MIT
Tags:
  utilities
  windows
Installer:
  Installer Type: burn
  Installer Url: https://github.com/microsoft/PowerToys/releases/download/v0.86.0/PowerToysSetup.exe
  Release Date: 2024-11-01
";
        let details = parse_winget_show("Microsoft.PowerToys", sample);
        assert_eq!(details.name, "PowerToys (Preview)");
        assert_eq!(details.version, "0.86.0");
        assert_eq!(details.publisher, "Microsoft Corporation");
        assert!(details.description.contains("streamline their Windows experience"));
        assert_eq!(details.license, "MIT");
        assert_eq!(details.installer_type, "burn");
        assert_eq!(details.release_date, "2024-11-01");
        assert_eq!(details.tags, vec!["utilities", "windows"]);
    }

    #[test]
    fn parses_winget_export_json() {
        let json = r#"{
            "$schema": "https://aka.ms/winget-packages.schema.2.0.json",
            "CreationDate": "2026-11-28T05:00:00Z",
            "Sources": [
                {
                    "SourceDetails": {
                        "Argument": "https://cdn.winget.microsoft.com/cache",
                        "Identifier": "Microsoft.Winget.Source_8wekyb3d8bbwe",
                        "Name": "winget",
                        "Type": "Microsoft.PreIndexed.Package"
                    },
                    "Packages": [
                        { "PackageIdentifier": "Git.Git", "Version": "2.47.1" },
                        { "PackageIdentifier": "7zip.7zip" }
                    ]
                }
            ]
        }"#;
        let parsed = parse_export_json(json).expect("should parse valid json");
        assert_eq!(parsed.sources.len(), 1);
        assert_eq!(parsed.sources[0].packages.len(), 2);
        assert_eq!(parsed.sources[0].packages[0].package_identifier, "Git.Git");
    }
}
