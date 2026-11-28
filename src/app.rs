// Copyright (c) 2026 Sudesh
// SPDX-License-Identifier: MIT

use crate::charts::{kpi_card, source_distribution_chart, top_namespaces_chart, update_health_donut};
use crate::models::{
    ImportPreview, InstallScope, InstalledFilter, JobStatus, NavTab, OperationJob, OperationKind,
    PackageDetails, SortColumn, WingetOptions, WingetPackage,
};
use crate::parser::parse_export_json;
use crate::theme::{
    accent_button, apply_win11_theme, card_frame, configure_win11_fonts, danger_button,
    status_pill, Win11Palette,
};
use crate::winget::{
    format_command_preview, launch_in_terminal, sample_packages, spawn_execute_job,
    spawn_refresh_installed, spawn_search, spawn_show_details, JobControl, WorkerEvent,
};
use egui::{Align, Color32, Context, CornerRadius, Layout, Margin, RichText, ScrollArea, Stroke, Ui};
use egui_extras::{Column, TableBuilder};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
enum ConfirmDialog {
    Uninstall(Vec<(String, String)>),
    UpgradeAll,
}

pub struct WingetDeckApp {
    // Async channel
    tx: Sender<WorkerEvent>,
    rx: Receiver<WorkerEvent>,

    // Theme & UI layout
    dark_mode: bool,
    active_tab: NavTab,
    show_options_window: bool,
    show_console_drawer: bool,
    status_banner: Option<(String, bool)>, // (message, is_error)
    demo_mode: bool,

    // Winget runtime info & options
    winget_version: Option<String>,
    options: WingetOptions,

    // Installed & Updates state
    installed: Vec<WingetPackage>,
    updates: Vec<WingetPackage>,
    loading_installed: bool,
    installed_error: Option<String>,
    installed_filter_text: String,
    installed_filter_mode: InstalledFilter,
    sort_col: SortColumn,
    sort_asc: bool,

    // Multi-select sets (keyed by package ID)
    selected_installed: BTreeSet<String>,
    selected_updates: BTreeSet<String>,
    selected_search: BTreeSet<String>,

    // Discover / Search state
    search_query: String,
    last_search_query: String,
    search_results: Vec<WingetPackage>,
    loading_search: bool,
    search_error: Option<String>,

    // Right inspector drawer
    inspected_pkg: Option<WingetPackage>,
    details_cache: HashMap<String, PackageDetails>,
    details_loading_id: Option<String>,
    details_error: Option<String>,

    // Operation queue & console logs
    next_job_id: u64,
    jobs: Vec<OperationJob>,
    active_job_id: Option<u64>,
    active_job_control: Option<JobControl>,
    selected_job_id: Option<u64>,
    needs_refresh_after_queue: bool,

    // Modals
    confirm_dialog: Option<ConfirmDialog>,
    import_preview: Option<ImportPreview>,
}

impl WingetDeckApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_win11_fonts(&cc.egui_ctx);
        let dark_mode = cc
            .egui_ctx
            .system_theme()
            .map(|t| t == egui::Theme::Dark)
            .unwrap_or(true);
        apply_win11_theme(&cc.egui_ctx, dark_mode);

        let (tx, rx) = mpsc::channel();
        let mut app = Self {
            tx,
            rx,
            dark_mode,
            active_tab: NavTab::Overview,
            show_options_window: false,
            show_console_drawer: false,
            status_banner: None,
            demo_mode: false,
            winget_version: None,
            options: WingetOptions::default(),
            installed: Vec::new(),
            updates: Vec::new(),
            loading_installed: false,
            installed_error: None,
            installed_filter_text: String::new(),
            installed_filter_mode: InstalledFilter::All,
            sort_col: SortColumn::Name,
            sort_asc: true,
            selected_installed: BTreeSet::new(),
            selected_updates: BTreeSet::new(),
            selected_search: BTreeSet::new(),
            search_query: String::new(),
            last_search_query: String::new(),
            search_results: Vec::new(),
            loading_search: false,
            search_error: None,
            inspected_pkg: None,
            details_cache: HashMap::new(),
            details_loading_id: None,
            details_error: None,
            next_job_id: 1,
            jobs: Vec::new(),
            active_job_id: None,
            active_job_control: None,
            selected_job_id: None,
            needs_refresh_after_queue: false,
            confirm_dialog: None,
            import_preview: None,
        };

        app.trigger_refresh(&cc.egui_ctx);
        app
    }

    fn trigger_refresh(&mut self, ctx: &Context) {
        if self.loading_installed {
            return;
        }
        self.loading_installed = true;
        self.installed_error = None;
        self.demo_mode = false;
        spawn_refresh_installed(self.options.include_unknown, self.tx.clone(), ctx.clone());
    }

    fn trigger_search(&mut self, ctx: &Context, query: String) {
        let trimmed = query.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        self.search_query = trimmed.clone();
        self.last_search_query = trimmed.clone();
        self.loading_search = true;
        self.search_error = None;
        self.selected_search.clear();
        spawn_search(trimmed, self.tx.clone(), ctx.clone());
    }

    fn inspect_package(&mut self, ctx: &Context, pkg: WingetPackage) {
        let id = pkg.id.clone();
        self.inspected_pkg = Some(pkg);
        self.details_error = None;
        if !self.details_cache.contains_key(&id) {
            self.details_loading_id = Some(id.clone());
            spawn_show_details(id, self.tx.clone(), ctx.clone());
        } else {
            self.details_loading_id = None;
        }
    }

    fn enqueue_job(&mut self, ctx: &Context, kind: OperationKind) {
        let job_id = self.next_job_id;
        self.next_job_id += 1;
        let options = self.options.clone();
        let command_preview = format_command_preview(&kind, &options);
        if kind.mutates_installed() {
            self.needs_refresh_after_queue = true;
        }
        self.jobs.push(OperationJob {
            job_id,
            kind,
            options,
            status: JobStatus::Pending,
            command_preview,
            exit_code: None,
            output_lines: Vec::new(),
            started_at: None,
            finished_at: None,
            last_output_at: None,
        });
        if self.active_job_id.is_none() {
            self.selected_job_id = Some(job_id);
        }
        self.show_console_drawer = true;
        self.pump_job_queue(ctx);
    }

    fn cancel_active_job(&mut self) {
        if let Some(ctrl) = &self.active_job_control {
            ctrl.cancel();
            self.status_banner = Some((
                "Cancelling active installer and child processes...".into(),
                false,
            ));
        }
    }

    fn cancel_all_jobs(&mut self) {
        for job in &mut self.jobs {
            if job.status == JobStatus::Pending {
                job.status = JobStatus::Cancelled;
                job.output_lines
                    .push("Skipped (queue cancelled by user).".into());
            }
        }
        self.cancel_active_job();
    }

    fn pump_job_queue(&mut self, ctx: &Context) {
        if self.active_job_id.is_some() {
            return;
        }
        if let Some(job) = self.jobs.iter().find(|j| j.status == JobStatus::Pending) {
            let job_id = job.job_id;
            let kind = job.kind.clone();
            let options = job.options.clone();
            let control = JobControl::new();
            self.active_job_id = Some(job_id);
            self.active_job_control = Some(control.clone());
            spawn_execute_job(job_id, kind, options, control, self.tx.clone(), ctx.clone());
        } else if self.needs_refresh_after_queue {
            self.needs_refresh_after_queue = false;
            self.trigger_refresh(ctx);
        }
    }

    fn process_events(&mut self, ctx: &Context) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                WorkerEvent::InstalledLoaded {
                    packages,
                    updates,
                    winget_version,
                    error,
                } => {
                    self.loading_installed = false;
                    if winget_version.is_some() {
                        self.winget_version = winget_version;
                    }
                    if let Some(err) = error {
                        self.installed_error = Some(err);
                    } else {
                        self.installed = packages;
                        self.updates = updates;
                        let valid_ids: HashSet<&str> =
                            self.installed.iter().map(|p| p.id.as_str()).collect();
                        self.selected_installed
                            .retain(|id| valid_ids.contains(id.as_str()));
                        let valid_up_ids: HashSet<&str> =
                            self.updates.iter().map(|p| p.id.as_str()).collect();
                        self.selected_updates
                            .retain(|id| valid_up_ids.contains(id.as_str()));
                    }
                }
                WorkerEvent::SearchLoaded {
                    query,
                    packages,
                    error,
                } => {
                    if query == self.last_search_query {
                        self.loading_search = false;
                        self.search_results = packages;
                        self.search_error = error;
                    }
                }
                WorkerEvent::DetailsLoaded { id, details } => {
                    if self.details_loading_id.as_deref() == Some(id.as_str()) {
                        self.details_loading_id = None;
                    }
                    match details {
                        Ok(info) => {
                            self.details_cache.insert(id, *info);
                            self.details_error = None;
                        }
                        Err(err) => {
                            if self.inspected_pkg.as_ref().map(|p| p.id.as_str())
                                == Some(id.as_str())
                            {
                                self.details_error = Some(err);
                            }
                        }
                    }
                }
                WorkerEvent::JobStarted { job_id } => {
                    let now = Instant::now();
                    if let Some(job) = self.jobs.iter_mut().find(|j| j.job_id == job_id) {
                        job.status = JobStatus::Running;
                        job.started_at = Some(now);
                        job.last_output_at = Some(now);
                    }
                    self.selected_job_id = Some(job_id);
                }
                WorkerEvent::JobOutput { job_id, line } => {
                    if let Some(job) = self.jobs.iter_mut().find(|j| j.job_id == job_id) {
                        job.output_lines.push(line);
                        job.last_output_at = Some(Instant::now());
                    }
                }
                WorkerEvent::JobFinished {
                    job_id,
                    success,
                    cancelled,
                    exit_code,
                } => {
                    let mut job_title = String::new();
                    if let Some(job) = self.jobs.iter_mut().find(|j| j.job_id == job_id) {
                        job.status = if cancelled {
                            JobStatus::Cancelled
                        } else if success {
                            JobStatus::Succeeded
                        } else {
                            JobStatus::Failed
                        };
                        job.exit_code = exit_code;
                        job.finished_at = Some(Instant::now());
                        job_title = job.kind.title();
                    }
                    if self.active_job_id == Some(job_id) {
                        self.active_job_id = None;
                        self.active_job_control = None;
                    }
                    self.status_banner = Some((
                        if cancelled {
                            format!("Cancelled: {}", job_title)
                        } else if success {
                            format!("Completed: {}", job_title)
                        } else {
                            format!("Failed: {} (check console log)", job_title)
                        },
                        !success && !cancelled,
                    ));
                    self.pump_job_queue(ctx);
                }
            }
        }
    }

    fn handle_export_json(&mut self, ctx: &Context, selected_only: bool) {
        let dialog = rfd::FileDialog::new()
            .set_title("Export Winget Packages to JSON")
            .set_file_name("winget-packages.json")
            .add_filter("JSON Files", &["json"]);

        if let Some(path) = dialog.save_file() {
            let selected_ids = if selected_only {
                let ids: Vec<(String, Option<String>)> = self
                    .installed
                    .iter()
                    .filter(|p| self.selected_installed.contains(&p.id))
                    .map(|p| (p.id.clone(), Some(p.version.clone())))
                    .collect();
                if ids.is_empty() {
                    self.status_banner =
                        Some(("No installed packages selected for export.".into(), true));
                    return;
                }
                Some(ids)
            } else {
                None
            };
            self.enqueue_job(
                ctx,
                OperationKind::ExportJson { path, selected_ids },
            );
        }
    }

    fn handle_import_json_picker(&mut self) {
        let dialog = rfd::FileDialog::new()
            .set_title("Import Winget Packages JSON")
            .add_filter("JSON Files", &["json"]);

        if let Some(path) = dialog.pick_file() {
            match std::fs::read_to_string(&path) {
                Ok(content) => match parse_export_json(&content) {
                    Ok(export_file) => {
                        let packages: Vec<_> = export_file
                            .sources
                            .into_iter()
                            .flat_map(|s| s.packages)
                            .collect();
                        let selected_ids: BTreeSet<String> = packages
                            .iter()
                            .map(|p| p.package_identifier.clone())
                            .collect();
                        self.import_preview = Some(ImportPreview {
                            path,
                            packages,
                            selected_ids,
                        });
                    }
                    Err(e) => {
                        self.status_banner = Some((e, true));
                    }
                },
                Err(e) => {
                    self.status_banner =
                        Some((format!("Could not read file: {}", e), true));
                }
            }
        }
    }

    fn filtered_installed_indices(&self) -> Vec<usize> {
        let query = self.installed_filter_text.trim().to_lowercase();
        let mut indices: Vec<usize> = self
            .installed
            .iter()
            .enumerate()
            .filter(|(_, pkg)| {
                let matches_mode = match self.installed_filter_mode {
                    InstalledFilter::All => true,
                    InstalledFilter::UpdatableOnly => pkg.has_update(),
                    InstalledFilter::UpToDateOnly => !pkg.has_update(),
                    InstalledFilter::WingetSource => pkg.source.eq_ignore_ascii_case("winget"),
                    InstalledFilter::StoreOrOther => !pkg.source.eq_ignore_ascii_case("winget"),
                };
                if !matches_mode {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                pkg.name.to_lowercase().contains(&query)
                    || pkg.id.to_lowercase().contains(&query)
                    || pkg.source.to_lowercase().contains(&query)
                    || pkg.version.to_lowercase().contains(&query)
            })
            .map(|(i, _)| i)
            .collect();

        indices.sort_by(|&a, &b| {
            let pa = &self.installed[a];
            let pb = &self.installed[b];
            let ord = match self.sort_col {
                SortColumn::Name => pa.name.to_lowercase().cmp(&pb.name.to_lowercase()),
                SortColumn::Id => pa.id.to_lowercase().cmp(&pb.id.to_lowercase()),
                SortColumn::Version => pa.version.cmp(&pb.version),
                SortColumn::Available => pa
                    .available_version
                    .as_deref()
                    .unwrap_or("")
                    .cmp(pb.available_version.as_deref().unwrap_or("")),
                SortColumn::Source => pa
                    .display_source()
                    .to_lowercase()
                    .cmp(&pb.display_source().to_lowercase()),
            };
            if self.sort_asc { ord } else { ord.reverse() }
        });

        indices
    }

    fn pending_or_running_jobs(&self) -> usize {
        self.jobs
            .iter()
            .filter(|j| matches!(j.status, JobStatus::Pending | JobStatus::Running))
            .count()
    }

    fn is_installed(&self, id: &str) -> bool {
        self.installed
            .iter()
            .any(|p| p.id.eq_ignore_ascii_case(id))
    }

    fn load_sample_data(&mut self) {
        let (installed, updates) = sample_packages();
        self.installed = installed;
        self.updates = updates;
        self.installed_error = None;
        self.demo_mode = true;
        self.winget_version = Some("v1.9.25200 (Demo)".into());
        self.status_banner = Some((
            "Loaded sample Windows 11 package dataset for UI preview.".into(),
            false,
        ));
    }

    // ==================== UI RENDERERS ====================

    fn render_sidebar(&mut self, ctx: &Context, p: &Win11Palette) {
        egui::SidePanel::left("nav_sidebar")
            .resizable(false)
            .exact_width(215.0)
            .frame(
                egui::Frame::NONE
                    .fill(p.sidebar_bg)
                    .stroke(Stroke::new(1.0_f32, p.card_border))
                    .inner_margin(Margin::symmetric(12, 14)),
            )
            .show(ctx, |ui| {
                // App Title Brand Header
                ui.horizontal(|ui| {
                    let (badge_rect, _) =
                        ui.allocate_exact_size(egui::vec2(30.0, 30.0), egui::Sense::hover());
                    ui.painter().rect_filled(badge_rect, CornerRadius::same(7), p.accent);
                    ui.painter().text(
                        badge_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "W",
                        egui::FontId::proportional(17.0),
                        p.accent_text,
                    );
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(
                            RichText::new("WingetDeck")
                                .size(15.5)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.label(
                            RichText::new(
                                self.winget_version
                                    .as_deref()
                                    .unwrap_or("Windows 11 Manager"),
                            )
                            .size(11.0)
                            .color(p.text_muted),
                        );
                    });
                });

                ui.add_space(16.0);
                ui.label(
                    RichText::new("WORKSPACE")
                        .size(10.5)
                        .strong()
                        .color(p.text_muted),
                );
                ui.add_space(4.0);

                let installed_count = self.installed.len();
                let updates_count = self.updates.len();
                let active_jobs = self.pending_or_running_jobs();

                self.nav_item(ui, p, NavTab::Overview, "Overview", None, p.accent);
                self.nav_item(
                    ui,
                    p,
                    NavTab::Installed,
                    "Installed",
                    Some(installed_count),
                    p.text_secondary,
                );
                self.nav_item(
                    ui,
                    p,
                    NavTab::Updates,
                    "Updates",
                    Some(updates_count),
                    if updates_count > 0 { p.accent } else { p.text_secondary },
                );
                self.nav_item(ui, p, NavTab::Discover, "Discover & Search", None, p.purple);
                self.nav_item(
                    ui,
                    p,
                    NavTab::Queue,
                    "Queue & Logs",
                    if active_jobs > 0 {
                        Some(active_jobs)
                    } else if !self.jobs.is_empty() {
                        Some(self.jobs.len())
                    } else {
                        None
                    },
                    if active_jobs > 0 { p.warning } else { p.text_secondary },
                );

                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    ui.add_space(4.0);
                    // Theme switcher
                    let theme_label = if self.dark_mode {
                        "Switch to Light Theme"
                    } else {
                        "Switch to Dark Theme"
                    };
                    if ui
                        .add_sized(
                            [ui.available_width(), 30.0],
                            egui::Button::new(theme_label),
                        )
                        .clicked()
                    {
                        self.dark_mode = !self.dark_mode;
                        apply_win11_theme(ctx, self.dark_mode);
                    }

                    ui.add_space(4.0);
                    if ui
                        .add_sized(
                            [ui.available_width(), 30.0],
                            egui::Button::new("Winget Options..."),
                        )
                        .clicked()
                    {
                        self.show_options_window = !self.show_options_window;
                    }

                    ui.add_space(6.0);
                    // Quick options summary pill
                    let mode_str = format!(
                        "{} | Scope: {}",
                        if self.options.silent {
                            "Silent"
                        } else {
                            "Interactive"
                        },
                        self.options.scope.label()
                    );
                    ui.label(RichText::new(mode_str).size(11.0).color(p.text_muted));
                });
            });
    }

    fn nav_item(
        &mut self,
        ui: &mut Ui,
        p: &Win11Palette,
        tab: NavTab,
        label: &str,
        badge: Option<usize>,
        badge_color: Color32,
    ) {
        let selected = self.active_tab == tab;
        let desired = egui::vec2(ui.available_width(), 36.0);
        let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::click());

        if ui.is_rect_visible(rect) {
            let painter = ui.painter();
            let fill = if selected {
                p.card_bg
            } else if response.hovered() {
                p.card_hover_bg
            } else {
                Color32::TRANSPARENT
            };
            painter.rect_filled(rect, CornerRadius::same(6), fill);

            if selected {
                let pill = egui::Rect::from_min_size(
                    egui::pos2(rect.left() + 2.0, rect.top() + 8.0),
                    egui::vec2(3.5, rect.height() - 16.0),
                );
                painter.rect_filled(pill, CornerRadius::same(2), p.accent);
            }

            painter.text(
                egui::pos2(rect.left() + 14.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(13.5),
                if selected {
                    p.text_primary
                } else {
                    p.text_secondary
                },
            );

            if let Some(count) = badge {
                let text = count.to_string();
                let badge_w = (text.len() as f32 * 7.5 + 14.0).max(24.0);
                let badge_rect = egui::Rect::from_min_size(
                    egui::pos2(rect.right() - badge_w - 8.0, rect.center().y - 9.0),
                    egui::vec2(badge_w, 18.0),
                );
                let bg = if badge_color == p.accent {
                    p.accent_soft
                } else if badge_color == p.warning {
                    p.warning_soft
                } else {
                    p.subtle_bg
                };
                painter.rect_filled(badge_rect, CornerRadius::same(9), bg);
                painter.text(
                    badge_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    text,
                    egui::FontId::proportional(11.0),
                    badge_color,
                );
            }
        }

        if response.clicked() {
            self.active_tab = tab;
        }
    }

    fn render_top_bar(&mut self, ctx: &Context, p: &Win11Palette) {
        egui::TopBottomPanel::top("top_command_bar")
            .frame(
                egui::Frame::NONE
                    .fill(p.canvas_bg)
                    .stroke(Stroke::new(1.0_f32, p.card_border))
                    .inner_margin(Margin::symmetric(18, 10)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let heading = match self.active_tab {
                        NavTab::Overview => "Overview",
                        NavTab::Installed => "Installed Packages",
                        NavTab::Updates => "Available Updates",
                        NavTab::Discover => "Discover & Search Winget",
                        NavTab::Queue => "Operation Queue & Console",
                    };
                    ui.label(
                        RichText::new(heading)
                            .size(19.0)
                            .strong()
                            .color(p.text_primary),
                    );

                    if self.demo_mode {
                        ui.add_space(6.0);
                        status_pill(ui, "DEMO DATA", p.warning_soft, p.warning);
                    }
                    if self.loading_installed {
                        ui.add_space(6.0);
                        ui.spinner();
                        ui.label(
                            RichText::new("Querying winget...")
                                .size(12.0)
                                .color(p.text_muted),
                        );
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if accent_button(ui, p, "Update All")
                            .on_hover_text("Run `winget upgrade --all`")
                            .clicked()
                        {
                            self.confirm_dialog = Some(ConfirmDialog::UpgradeAll);
                        }

                        if ui
                            .button("Import JSON")
                            .on_hover_text("Load a Winget JSON package list to preview & install")
                            .clicked()
                        {
                            self.handle_import_json_picker();
                        }

                        if ui
                            .button("Export JSON")
                            .on_hover_text("Export all installed winget packages to JSON")
                            .clicked()
                        {
                            self.handle_export_json(ctx, false);
                        }

                        if ui
                            .add_enabled(!self.loading_installed, egui::Button::new("Refresh"))
                            .clicked()
                        {
                            self.trigger_refresh(ctx);
                        }

                        let console_label = if self.show_console_drawer {
                            "Hide Console"
                        } else {
                            "Console"
                        };
                        if ui.button(console_label).clicked() {
                            self.show_console_drawer = !self.show_console_drawer;
                        }
                    });
                });

                if let Some((msg, is_err)) = self.status_banner.clone() {
                    ui.add_space(6.0);
                    let (bg, fg) = if is_err {
                        (p.danger_soft, p.danger)
                    } else {
                        (p.success_soft, p.success)
                    };
                    egui::Frame::NONE
                        .fill(bg)
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(10, 5))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(msg).size(12.0).color(fg));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.small_button("Dismiss").clicked() {
                                        self.status_banner = None;
                                    }
                                });
                            });
                        });
                }
            });
    }

    fn render_error_banner_if_any(&mut self, ctx: &Context, ui: &mut Ui, p: &Win11Palette) {
        if let Some(err) = self.installed_error.clone() {
            egui::Frame::NONE
                .fill(p.danger_soft)
                .stroke(Stroke::new(1.0_f32, p.danger.gamma_multiply(0.5)))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new("Could not query winget:")
                                .strong()
                                .color(p.danger),
                        );
                        ui.label(RichText::new(err).color(p.text_primary));
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Retry winget").clicked() {
                            self.trigger_refresh(ctx);
                        }
                        if ui.button("Load Sample Data (Preview UI)").clicked() {
                            self.load_sample_data();
                        }
                    });
                });
            ui.add_space(10.0);
        }
    }

    fn render_overview(&mut self, ctx: &Context, ui: &mut Ui, p: &Win11Palette) {
        ScrollArea::vertical().show(ui, |ui| {
            self.render_error_banner_if_any(ctx, ui, p);

            let total_installed = self.installed.len();
            let updates_count = self.updates.len();
            let unique_sources: BTreeSet<&str> = self
                .installed
                .iter()
                .map(|pkg| pkg.display_source())
                .collect();
            let active_jobs = self.pending_or_running_jobs();

            // Row 1: 4 KPI Cards
            ui.columns(4, |cols| {
                if kpi_card(
                    &mut cols[0],
                    p,
                    "Installed Packages",
                    &total_installed.to_string(),
                    "Click to browse all",
                    p.accent,
                )
                .clicked()
                {
                    self.active_tab = NavTab::Installed;
                }

                if kpi_card(
                    &mut cols[1],
                    p,
                    "Updates Available",
                    &updates_count.to_string(),
                    if updates_count > 0 {
                        "Ready to upgrade"
                    } else {
                        "Everything up to date"
                    },
                    if updates_count > 0 {
                        p.warning
                    } else {
                        p.success
                    },
                )
                .clicked()
                {
                    self.active_tab = NavTab::Updates;
                }

                if kpi_card(
                    &mut cols[2],
                    p,
                    "Package Sources",
                    &unique_sources.len().to_string(),
                    &if unique_sources.is_empty() {
                        "winget / msstore".into()
                    } else {
                        unique_sources.into_iter().collect::<Vec<_>>().join(", ")
                    },
                    p.purple,
                )
                .clicked()
                {
                    self.active_tab = NavTab::Installed;
                }

                if kpi_card(
                    &mut cols[3],
                    p,
                    "Operation Queue",
                    &active_jobs.to_string(),
                    &format!("{} total jobs logged", self.jobs.len()),
                    p.teal,
                )
                .clicked()
                {
                    self.active_tab = NavTab::Queue;
                }
            });

            ui.add_space(14.0);

            // Row 2: Visual Charts (Donut + Source Distribution)
            ui.columns(2, |cols| {
                update_health_donut(&mut cols[0], p, &self.installed);
                source_distribution_chart(&mut cols[1], p, &self.installed);
            });

            ui.add_space(14.0);

            // Row 3: Top Namespaces + Quick Pending Updates Card
            ui.columns(2, |cols| {
                top_namespaces_chart(&mut cols[0], p, &self.installed);

                card_frame(p).show(&mut cols[1], |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("Pending Updates")
                                    .size(15.0)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.label(
                                RichText::new("One-click upgrade for packages with newer releases")
                                    .size(11.5)
                                    .color(p.text_muted),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if !self.updates.is_empty()
                                && ui.button("View All").clicked()
                            {
                                self.active_tab = NavTab::Updates;
                            }
                        });
                    });
                    ui.add_space(8.0);

                    if self.updates.is_empty() {
                        ui.label(
                            RichText::new("All tracked winget packages are up to date.")
                                .size(12.5)
                                .color(p.success),
                        );
                    } else {
                        let preview: Vec<WingetPackage> =
                            self.updates.iter().take(6).cloned().collect();
                        for pkg in preview {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&pkg.name)
                                        .size(12.5)
                                        .strong()
                                        .color(p.text_primary),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.small_button("Update").clicked() {
                                        self.enqueue_job(
                                            ctx,
                                            OperationKind::Upgrade {
                                                id: pkg.id.clone(),
                                                name: pkg.name.clone(),
                                            },
                                        );
                                    }
                                    let avail =
                                        pkg.available_version.as_deref().unwrap_or("latest");
                                    status_pill(
                                        ui,
                                        &format!("{} -> {}", pkg.version, avail),
                                        p.accent_soft,
                                        p.accent,
                                    );
                                });
                            });
                            ui.separator();
                        }
                    }
                });
            });
        });
    }

    fn render_installed(&mut self, ctx: &Context, ui: &mut Ui, p: &Win11Palette) {
        self.render_error_banner_if_any(ctx, ui, p);

        // Filter & Search bar
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.installed_filter_text)
                    .hint_text("Filter by name, package ID, version, or source...")
                    .desired_width(300.0),
            );
            if !self.installed_filter_text.is_empty() && ui.button("Clear").clicked() {
                self.installed_filter_text.clear();
            }

            ui.separator();
            for mode in [
                InstalledFilter::All,
                InstalledFilter::UpdatableOnly,
                InstalledFilter::UpToDateOnly,
                InstalledFilter::WingetSource,
                InstalledFilter::StoreOrOther,
            ] {
                let active = self.installed_filter_mode == mode;
                if ui.selectable_label(active, mode.label()).clicked() {
                    self.installed_filter_mode = mode;
                }
            }
        });

        let visible_indices = self.filtered_installed_indices();
        let visible_ids: Vec<String> = visible_indices
            .iter()
            .map(|&i| self.installed[i].id.clone())
            .collect();

        ui.add_space(6.0);

        // Contextual Batch Operations Bar
        self.render_batch_bar_installed(ctx, ui, p, &visible_ids);
        ui.add_space(6.0);

        // Virtualized Table
        let mut clicked_inspect: Option<WingetPackage> = None;
        let mut clicked_upgrade: Option<WingetPackage> = None;
        let mut clicked_uninstall: Option<WingetPackage> = None;

        let available_h = ui.available_height().max(200.0);
        card_frame(p).inner_margin(Margin::same(8)).show(ui, |ui| {
            TableBuilder::new(ui)
                .striped(true)
                .resizable(true)
                .cell_layout(Layout::left_to_right(Align::Center))
                .min_scrolled_height(available_h - 16.0)
                .column(Column::exact(28.0)) // Checkbox
                .column(Column::remainder().at_least(170.0)) // Name
                .column(Column::remainder().at_least(170.0)) // ID
                .column(Column::initial(110.0).at_least(80.0)) // Version
                .column(Column::initial(120.0).at_least(90.0)) // Status / Available
                .column(Column::initial(78.0).at_least(65.0)) // Source
                .column(Column::exact(150.0)) // Actions
                .header(26.0, |mut header| {
                    header.col(|ui| {
                        let all_vis_selected = !visible_ids.is_empty()
                            && visible_ids
                                .iter()
                                .all(|id| self.selected_installed.contains(id));
                        let mut checked = all_vis_selected;
                        if ui.checkbox(&mut checked, "").changed() {
                            if checked {
                                for id in &visible_ids {
                                    self.selected_installed.insert(id.clone());
                                }
                            } else {
                                for id in &visible_ids {
                                    self.selected_installed.remove(id);
                                }
                            }
                        }
                    });
                    header.col(|ui| self.sort_header(ui, "Name", SortColumn::Name));
                    header.col(|ui| self.sort_header(ui, "Package ID", SortColumn::Id));
                    header.col(|ui| self.sort_header(ui, "Version", SortColumn::Version));
                    header.col(|ui| self.sort_header(ui, "Update Status", SortColumn::Available));
                    header.col(|ui| self.sort_header(ui, "Source", SortColumn::Source));
                    header.col(|ui| {
                        ui.label(RichText::new("Actions").strong());
                    });
                })
                .body(|body| {
                    body.rows(30.0, visible_indices.len(), |mut row| {
                        let pkg = &self.installed[visible_indices[row.index()]];
                        let is_inspected = self
                            .inspected_pkg
                            .as_ref()
                            .map(|ip| ip.id == pkg.id)
                            .unwrap_or(false);
                        row.set_selected(is_inspected);

                        row.col(|ui| {
                            let mut checked = self.selected_installed.contains(&pkg.id);
                            if ui.checkbox(&mut checked, "").changed() {
                                if checked {
                                    self.selected_installed.insert(pkg.id.clone());
                                } else {
                                    self.selected_installed.remove(&pkg.id);
                                }
                            }
                        });
                        row.col(|ui| {
                            let resp = ui.add(
                                egui::Label::new(
                                    RichText::new(&pkg.name)
                                        .strong()
                                        .color(p.text_primary),
                                )
                                .truncate()
                                .sense(egui::Sense::click()),
                            );
                            if resp.clicked() {
                                clicked_inspect = Some(pkg.clone());
                            }
                        });
                        row.col(|ui| {
                            let resp = ui.add(
                                egui::Label::new(
                                    RichText::new(&pkg.id)
                                        .monospace()
                                        .size(11.5)
                                        .color(p.text_secondary),
                                )
                                .truncate()
                                .sense(egui::Sense::click()),
                            );
                            if resp.clicked() {
                                clicked_inspect = Some(pkg.clone());
                            }
                        });
                        row.col(|ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&pkg.version)
                                        .monospace()
                                        .size(11.5)
                                        .color(p.text_secondary),
                                )
                                .truncate(),
                            );
                        });
                        row.col(|ui| {
                            if let Some(avail) = &pkg.available_version {
                                status_pill(ui, &format!("-> {}", avail), p.accent_soft, p.accent);
                            } else {
                                status_pill(ui, "Current", p.success_soft, p.success);
                            }
                        });
                        row.col(|ui| {
                            let src = pkg.display_source();
                            let (bg, fg) = if src.eq_ignore_ascii_case("winget") {
                                (p.subtle_bg, p.text_secondary)
                            } else if src.eq_ignore_ascii_case("msstore") {
                                (p.accent_soft, p.purple)
                            } else {
                                (p.subtle_bg, p.text_muted)
                            };
                            status_pill(ui, src, bg, fg);
                        });
                        row.col(|ui| {
                            ui.horizontal(|ui| {
                                if pkg.has_update() && ui.small_button("Update").clicked() {
                                    clicked_upgrade = Some(pkg.clone());
                                }
                                if danger_button(ui, p, "Uninstall").clicked() {
                                    clicked_uninstall = Some(pkg.clone());
                                }
                            });
                        });
                    });
                });
        });

        if let Some(pkg) = clicked_inspect {
            self.inspect_package(ctx, pkg);
        }
        if let Some(pkg) = clicked_upgrade {
            self.enqueue_job(
                ctx,
                OperationKind::Upgrade {
                    id: pkg.id,
                    name: pkg.name,
                },
            );
        }
        if let Some(pkg) = clicked_uninstall {
            self.confirm_dialog = Some(ConfirmDialog::Uninstall(vec![(pkg.id, pkg.name)]));
        }
    }

    fn render_batch_bar_installed(
        &mut self,
        ctx: &Context,
        ui: &mut Ui,
        p: &Win11Palette,
        visible_ids: &[String],
    ) {
        let count = self.selected_installed.len();
        egui::Frame::NONE
            .fill(if count > 0 { p.accent_soft } else { p.subtle_bg })
            .stroke(Stroke::new(
                1.0_f32,
                if count > 0 { p.accent } else { p.card_border },
            ))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Showing {} of {} packages  |  {} selected",
                            visible_ids.len(),
                            self.installed.len(),
                            count
                        ))
                        .size(12.5)
                        .strong()
                        .color(p.text_primary),
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if count > 0 {
                            if ui.small_button("Clear Selection").clicked() {
                                self.selected_installed.clear();
                            }

                            if danger_button(ui, p, &format!("Uninstall Selected ({})", count))
                                .clicked()
                            {
                                let targets: Vec<(String, String)> = self
                                    .installed
                                    .iter()
                                    .filter(|pkg| self.selected_installed.contains(&pkg.id))
                                    .map(|pkg| (pkg.id.clone(), pkg.name.clone()))
                                    .collect();
                                if !targets.is_empty() {
                                    self.confirm_dialog = Some(ConfirmDialog::Uninstall(targets));
                                }
                            }

                            if ui
                                .button(format!("Export Selected JSON ({})", count))
                                .clicked()
                            {
                                self.handle_export_json(ctx, true);
                            }

                            let updatable_selected: Vec<WingetPackage> = self
                                .installed
                                .iter()
                                .filter(|pkg| {
                                    self.selected_installed.contains(&pkg.id) && pkg.has_update()
                                })
                                .cloned()
                                .collect();
                            if !updatable_selected.is_empty()
                                && accent_button(
                                    ui,
                                    p,
                                    &format!("Update Selected ({})", updatable_selected.len()),
                                )
                                .clicked()
                            {
                                for pkg in updatable_selected {
                                    self.enqueue_job(
                                        ctx,
                                        OperationKind::Upgrade {
                                            id: pkg.id,
                                            name: pkg.name,
                                        },
                                    );
                                }
                            }
                        } else if !visible_ids.is_empty()
                            && ui.small_button("Select All Visible").clicked()
                        {
                            for id in visible_ids {
                                self.selected_installed.insert(id.clone());
                            }
                        }
                    });
                });
            });
    }

    fn render_updates(&mut self, ctx: &Context, ui: &mut Ui, p: &Win11Palette) {
        self.render_error_banner_if_any(ctx, ui, p);

        ui.horizontal_wrapped(|ui| {
            let mut inc = self.options.include_unknown;
            if ui
                .checkbox(&mut inc, "Include packages with unknown installed version (--include-unknown)")
                .changed()
            {
                self.options.include_unknown = inc;
                self.trigger_refresh(ctx);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !self.updates.is_empty()
                    && accent_button(
                        ui,
                        p,
                        &format!("Update All ({})", self.updates.len()),
                    )
                    .clicked()
                {
                    self.confirm_dialog = Some(ConfirmDialog::UpgradeAll);
                }

                let sel_count = self.selected_updates.len();
                if sel_count > 0
                    && ui
                        .button(format!("Update Selected ({})", sel_count))
                        .clicked()
                {
                    let targets: Vec<WingetPackage> = self
                        .updates
                        .iter()
                        .filter(|pkg| self.selected_updates.contains(&pkg.id))
                        .cloned()
                        .collect();
                    for pkg in targets {
                        self.enqueue_job(
                            ctx,
                            OperationKind::Upgrade {
                                id: pkg.id,
                                name: pkg.name,
                            },
                        );
                    }
                    self.selected_updates.clear();
                }
            });
        });

        ui.add_space(8.0);

        if self.updates.is_empty() {
            card_frame(p).show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(28.0);
                    ui.label(
                        RichText::new("Everything is up to date")
                            .size(17.0)
                            .strong()
                            .color(p.success),
                    );
                    ui.label(
                        RichText::new(
                            "No pending winget upgrades were detected. Click Refresh to check again.",
                        )
                        .color(p.text_muted),
                    );
                    ui.add_space(28.0);
                });
            });
            return;
        }

        let mut clicked_inspect: Option<WingetPackage> = None;
        let mut clicked_upgrade: Option<WingetPackage> = None;

        let available_h = ui.available_height().max(200.0);
        card_frame(p).inner_margin(Margin::same(8)).show(ui, |ui| {
            TableBuilder::new(ui)
                .striped(true)
                .resizable(true)
                .cell_layout(Layout::left_to_right(Align::Center))
                .min_scrolled_height(available_h - 16.0)
                .column(Column::exact(28.0))
                .column(Column::remainder().at_least(180.0))
                .column(Column::remainder().at_least(170.0))
                .column(Column::initial(110.0))
                .column(Column::initial(120.0))
                .column(Column::initial(80.0))
                .column(Column::exact(90.0))
                .header(26.0, |mut header| {
                    header.col(|ui| {
                        let all_sel = !self.updates.is_empty()
                            && self
                                .updates
                                .iter()
                                .all(|u| self.selected_updates.contains(&u.id));
                        let mut checked = all_sel;
                        if ui.checkbox(&mut checked, "").changed() {
                            if checked {
                                for u in &self.updates {
                                    self.selected_updates.insert(u.id.clone());
                                }
                            } else {
                                self.selected_updates.clear();
                            }
                        }
                    });
                    header.col(|ui| {
                        ui.label(RichText::new("Name").strong());
                    });
                    header.col(|ui| {
                        ui.label(RichText::new("Package ID").strong());
                    });
                    header.col(|ui| {
                        ui.label(RichText::new("Installed").strong());
                    });
                    header.col(|ui| {
                        ui.label(RichText::new("Available").strong());
                    });
                    header.col(|ui| {
                        ui.label(RichText::new("Source").strong());
                    });
                    header.col(|ui| {
                        ui.label(RichText::new("Action").strong());
                    });
                })
                .body(|body| {
                    body.rows(30.0, self.updates.len(), |mut row| {
                        let pkg = &self.updates[row.index()];
                        row.col(|ui| {
                            let mut checked = self.selected_updates.contains(&pkg.id);
                            if ui.checkbox(&mut checked, "").changed() {
                                if checked {
                                    self.selected_updates.insert(pkg.id.clone());
                                } else {
                                    self.selected_updates.remove(&pkg.id);
                                }
                            }
                        });
                        row.col(|ui| {
                            if ui
                                .add(
                                    egui::Label::new(
                                        RichText::new(&pkg.name)
                                            .strong()
                                            .color(p.text_primary),
                                    )
                                    .truncate()
                                    .sense(egui::Sense::click()),
                                )
                                .clicked()
                            {
                                clicked_inspect = Some(pkg.clone());
                            }
                        });
                        row.col(|ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&pkg.id)
                                        .monospace()
                                        .size(11.5)
                                        .color(p.text_secondary),
                                )
                                .truncate(),
                            );
                        });
                        row.col(|ui| {
                            ui.label(
                                RichText::new(&pkg.version)
                                    .monospace()
                                    .size(11.5)
                                    .color(p.text_muted),
                            );
                        });
                        row.col(|ui| {
                            let avail = pkg.available_version.as_deref().unwrap_or("latest");
                            status_pill(ui, avail, p.accent_soft, p.accent);
                        });
                        row.col(|ui| {
                            status_pill(
                                ui,
                                pkg.display_source(),
                                p.subtle_bg,
                                p.text_secondary,
                            );
                        });
                        row.col(|ui| {
                            if accent_button(ui, p, "Update").clicked() {
                                clicked_upgrade = Some(pkg.clone());
                            }
                        });
                    });
                });
        });

        if let Some(pkg) = clicked_inspect {
            self.inspect_package(ctx, pkg);
        }
        if let Some(pkg) = clicked_upgrade {
            self.enqueue_job(
                ctx,
                OperationKind::Upgrade {
                    id: pkg.id,
                    name: pkg.name,
                },
            );
        }
    }

    fn render_discover(&mut self, ctx: &Context, ui: &mut Ui, p: &Win11Palette) {
        // Search Input Bar
        card_frame(p).show(ui, |ui| {
            ui.horizontal(|ui| {
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut self.search_query)
                        .hint_text("Search Winget catalog (e.g. vscode, firefox, git, powertoys, rust)...")
                        .desired_width((ui.available_width() - 120.0).max(200.0)),
                );
                let enter_pressed =
                    edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

                if (accent_button(ui, p, "Search").clicked() || enter_pressed)
                    && !self.search_query.trim().is_empty()
                {
                    let q = self.search_query.clone();
                    self.trigger_search(ctx, q);
                }

                if self.loading_search {
                    ui.spinner();
                }
            });

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Quick Explore:")
                        .size(12.0)
                        .color(p.text_muted),
                );
                for (label, query) in [
                    ("Browsers", "browser"),
                    ("Editors", "editor"),
                    ("Terminals", "terminal"),
                    ("Dev Tools", "git"),
                    ("Media", "vlc"),
                    ("Utilities", "powertoys"),
                    ("Runtimes", "python"),
                    ("Containers", "docker"),
                ] {
                    if ui.small_button(label).clicked() {
                        self.trigger_search(ctx, query.to_string());
                    }
                }
            });
        });

        ui.add_space(8.0);

        if let Some(err) = &self.search_error {
            egui::Frame::NONE
                .fill(p.danger_soft)
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.label(RichText::new(err).color(p.danger));
                });
            ui.add_space(6.0);
        }

        // Batch Install Bar for Search Results
        let sel_count = self.selected_search.len();
        if !self.search_results.is_empty() {
            egui::Frame::NONE
                .fill(if sel_count > 0 {
                    p.accent_soft
                } else {
                    p.subtle_bg
                })
                .stroke(Stroke::new(
                    1.0_f32,
                    if sel_count > 0 { p.accent } else { p.card_border },
                ))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::symmetric(12, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "{} results for \"{}\"  |  {} selected",
                                self.search_results.len(),
                                self.last_search_query,
                                sel_count
                            ))
                            .size(12.5)
                            .strong(),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if sel_count > 0 {
                                if ui.small_button("Clear").clicked() {
                                    self.selected_search.clear();
                                }
                                if accent_button(
                                    ui,
                                    p,
                                    &format!("Install Selected ({})", sel_count),
                                )
                                .clicked()
                                {
                                    let targets: Vec<WingetPackage> = self
                                        .search_results
                                        .iter()
                                        .filter(|pkg| self.selected_search.contains(&pkg.id))
                                        .cloned()
                                        .collect();
                                    for pkg in targets {
                                        self.enqueue_job(
                                            ctx,
                                            OperationKind::Install {
                                                id: pkg.id,
                                                name: pkg.name,
                                            },
                                        );
                                    }
                                    self.selected_search.clear();
                                }
                            }
                        });
                    });
                });
            ui.add_space(6.0);
        }

        if self.search_results.is_empty() && !self.loading_search {
            card_frame(p).show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(32.0);
                    ui.label(
                        RichText::new("Search the Windows Package Manager repository")
                            .size(15.5)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.label(
                        RichText::new(
                            "Enter a package name, publisher, or ID above, or click one of the Quick Explore tags.",
                        )
                        .color(p.text_muted),
                    );
                    ui.add_space(32.0);
                });
            });
            return;
        }

        let mut clicked_inspect: Option<WingetPackage> = None;
        let mut clicked_install: Option<WingetPackage> = None;

        let available_h = ui.available_height().max(200.0);
        card_frame(p).inner_margin(Margin::same(8)).show(ui, |ui| {
            TableBuilder::new(ui)
                .striped(true)
                .resizable(true)
                .cell_layout(Layout::left_to_right(Align::Center))
                .min_scrolled_height(available_h - 16.0)
                .column(Column::exact(28.0))
                .column(Column::remainder().at_least(180.0))
                .column(Column::remainder().at_least(180.0))
                .column(Column::initial(110.0))
                .column(Column::initial(85.0))
                .column(Column::exact(150.0))
                .header(26.0, |mut header| {
                    header.col(|ui| {
                        let all_sel = !self.search_results.is_empty()
                            && self
                                .search_results
                                .iter()
                                .all(|r| self.selected_search.contains(&r.id));
                        let mut checked = all_sel;
                        if ui.checkbox(&mut checked, "").changed() {
                            if checked {
                                for r in &self.search_results {
                                    self.selected_search.insert(r.id.clone());
                                }
                            } else {
                                self.selected_search.clear();
                            }
                        }
                    });
                    header.col(|ui| {
                        ui.label(RichText::new("Name").strong());
                    });
                    header.col(|ui| {
                        ui.label(RichText::new("Package ID").strong());
                    });
                    header.col(|ui| {
                        ui.label(RichText::new("Version").strong());
                    });
                    header.col(|ui| {
                        ui.label(RichText::new("Source").strong());
                    });
                    header.col(|ui| {
                        ui.label(RichText::new("Actions").strong());
                    });
                })
                .body(|body| {
                    body.rows(30.0, self.search_results.len(), |mut row| {
                        let pkg = &self.search_results[row.index()];
                        let already_installed = self.is_installed(&pkg.id);

                        row.col(|ui| {
                            let mut checked = self.selected_search.contains(&pkg.id);
                            if ui.checkbox(&mut checked, "").changed() {
                                if checked {
                                    self.selected_search.insert(pkg.id.clone());
                                } else {
                                    self.selected_search.remove(&pkg.id);
                                }
                            }
                        });
                        row.col(|ui| {
                            if ui
                                .add(
                                    egui::Label::new(
                                        RichText::new(&pkg.name)
                                            .strong()
                                            .color(p.text_primary),
                                    )
                                    .truncate()
                                    .sense(egui::Sense::click()),
                                )
                                .clicked()
                            {
                                clicked_inspect = Some(pkg.clone());
                            }
                        });
                        row.col(|ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&pkg.id)
                                        .monospace()
                                        .size(11.5)
                                        .color(p.text_secondary),
                                )
                                .truncate(),
                            );
                        });
                        row.col(|ui| {
                            ui.label(
                                RichText::new(&pkg.version)
                                    .monospace()
                                    .size(11.5)
                                    .color(p.text_secondary),
                            );
                        });
                        row.col(|ui| {
                            status_pill(
                                ui,
                                pkg.display_source(),
                                p.subtle_bg,
                                p.text_secondary,
                            );
                        });
                        row.col(|ui| {
                            ui.horizontal(|ui| {
                                if already_installed {
                                    status_pill(ui, "Installed", p.success_soft, p.success);
                                } else if accent_button(ui, p, "Install").clicked() {
                                    clicked_install = Some(pkg.clone());
                                }
                                if ui.small_button("Details").clicked() {
                                    clicked_inspect = Some(pkg.clone());
                                }
                            });
                        });
                    });
                });
        });

        if let Some(pkg) = clicked_inspect {
            self.inspect_package(ctx, pkg);
        }
        if let Some(pkg) = clicked_install {
            self.enqueue_job(
                ctx,
                OperationKind::Install {
                    id: pkg.id,
                    name: pkg.name,
                },
            );
        }
    }

    fn render_queue_view(&mut self, ui: &mut Ui, p: &Win11Palette) {
        let mut trigger_cancel_active = false;
        let mut trigger_cancel_all = false;
        let mut launch_terminal_job: Option<(OperationKind, WingetOptions)> = None;

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "{} total jobs  |  {} pending / running",
                    self.jobs.len(),
                    self.pending_or_running_jobs()
                ))
                .color(p.text_secondary),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Clear Finished").clicked() {
                    self.jobs.retain(|j| {
                        matches!(j.status, JobStatus::Pending | JobStatus::Running)
                    });
                }
                if self.pending_or_running_jobs() > 1
                    && danger_button(ui, p, "Cancel All Pending").clicked()
                {
                    trigger_cancel_all = true;
                }
                if self.active_job_id.is_some()
                    && danger_button(ui, p, "Cancel Current Job").clicked()
                {
                    trigger_cancel_active = true;
                }
            });
        });

        ui.add_space(8.0);

        if self.jobs.is_empty() {
            card_frame(p).show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(32.0);
                    ui.label(
                        RichText::new("No operations queued yet")
                            .size(15.5)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.label(
                        RichText::new(
                            "Install, update, uninstall, export, or import packages to see live progress and command output here.",
                        )
                        .color(p.text_muted),
                    );
                    ui.add_space(32.0);
                });
            });
            return;
        }

        ui.columns(2, |cols| {
            card_frame(p).show(&mut cols[0], |ui| {
                ui.label(RichText::new("Operations").strong().size(14.5));
                ui.add_space(6.0);
                ScrollArea::vertical()
                    .id_salt("queue_job_list")
                    .show(ui, |ui| {
                        for job in self.jobs.iter().rev() {
                            let is_sel = self.selected_job_id == Some(job.job_id);
                            let frame_fill = if is_sel { p.card_hover_bg } else { p.subtle_bg };
                            let resp = egui::Frame::NONE
                                .fill(frame_fill)
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if is_sel { p.accent } else { p.card_border },
                                ))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let (label, bg, fg) = match job.status {
                                            JobStatus::Pending => {
                                                ("PENDING", p.subtle_bg, p.text_muted)
                                            }
                                            JobStatus::Running => {
                                                ("RUNNING", p.accent_soft, p.accent)
                                            }
                                            JobStatus::Succeeded => {
                                                ("DONE", p.success_soft, p.success)
                                            }
                                            JobStatus::Failed => {
                                                ("FAILED", p.danger_soft, p.danger)
                                            }
                                            JobStatus::Cancelled => {
                                                ("CANCELLED", p.warning_soft, p.warning)
                                            }
                                        };
                                        status_pill(ui, label, bg, fg);
                                        if job.status == JobStatus::Running {
                                            ui.spinner();
                                        }
                                        if let Some(elapsed) = job.elapsed_display() {
                                            ui.label(
                                                RichText::new(elapsed)
                                                    .monospace()
                                                    .size(11.0)
                                                    .color(p.text_muted),
                                            );
                                        }
                                        ui.label(
                                            RichText::new(job.kind.title())
                                                .strong()
                                                .color(p.text_primary),
                                        );
                                    });
                                    ui.add_space(3.0);
                                    ui.label(
                                        RichText::new(&job.command_preview)
                                            .monospace()
                                            .size(11.0)
                                            .color(p.text_muted),
                                    );
                                })
                                .response
                                .interact(egui::Sense::click());

                            if resp.clicked() {
                                self.selected_job_id = Some(job.job_id);
                            }
                            ui.add_space(6.0);
                        }
                    });
            });

            card_frame(p).show(&mut cols[1], |ui| {
                let job = self
                    .selected_job_id
                    .and_then(|id| self.jobs.iter().find(|j| j.job_id == id))
                    .or_else(|| self.jobs.last());

                if let Some(job) = job {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("Output Log — {}", job.kind.title()))
                                .strong()
                                .size(14.0),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .small_button("Run in Terminal")
                                .on_hover_text(
                                    "Opens this command interactively in a visible Command Prompt (recommended for OEM installers or UAC prompts)",
                                )
                                .clicked()
                            {
                                launch_terminal_job =
                                    Some((job.kind.clone(), job.options.clone()));
                            }
                            if ui.small_button("Copy Command").clicked() {
                                ui.ctx().copy_text(job.command_preview.clone());
                            }
                        });
                    });
                    if job.idle_secs() >= 25 {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!(
                                "No new output for {}s — check your taskbar for a UAC / installer dialog, or click Cancel Current Job / Run in Terminal.",
                                job.idle_secs()
                            ))
                            .size(11.5)
                            .color(p.warning),
                        );
                    }
                    ui.separator();
                    ScrollArea::vertical()
                        .id_salt("queue_log_output")
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            for line in &job.output_lines {
                                ui.label(
                                    RichText::new(line)
                                        .monospace()
                                        .size(11.5)
                                        .color(p.text_secondary),
                                );
                            }
                        });
                }
            });
        });

        if trigger_cancel_all {
            self.cancel_all_jobs();
        } else if trigger_cancel_active {
            self.cancel_active_job();
        }
        if let Some((kind, opts)) = launch_terminal_job {
            match launch_in_terminal(&kind, &opts) {
                Ok(()) => {
                    self.status_banner = Some((
                        "Launched interactive terminal window for this package.".into(),
                        false,
                    ));
                }
                Err(e) => {
                    self.status_banner = Some((e, true));
                }
            }
        }
    }

    fn render_inspector_panel(&mut self, ctx: &Context, p: &Win11Palette) {
        let Some(pkg) = self.inspected_pkg.clone() else {
            return;
        };

        let mut close_inspector = false;
        let mut action_to_queue: Option<OperationKind> = None;
        let mut confirm_uninstall = false;

        egui::SidePanel::right("package_inspector")
            .resizable(true)
            .default_width(340.0)
            .min_width(280.0)
            .max_width(480.0)
            .frame(
                egui::Frame::NONE
                    .fill(p.sidebar_bg)
                    .stroke(Stroke::new(1.0_f32, p.card_border))
                    .inner_margin(Margin::same(14)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Package Details")
                            .size(15.0)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("Close").clicked() {
                            close_inspector = true;
                        }
                    });
                });
                ui.separator();

                ScrollArea::vertical().show(ui, |ui| {
                    ui.label(
                        RichText::new(&pkg.name)
                            .size(17.5)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(&pkg.id)
                                .monospace()
                                .size(12.0)
                                .color(p.accent),
                        );
                        if ui.small_button("Copy ID").clicked() {
                            ctx.copy_text(pkg.id.clone());
                            self.status_banner =
                                Some((format!("Copied package ID: {}", pkg.id), false));
                        }
                    });

                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        status_pill(
                            ui,
                            &format!("Version: {}", pkg.version),
                            p.subtle_bg,
                            p.text_primary,
                        );
                        if let Some(avail) = &pkg.available_version {
                            status_pill(
                                ui,
                                &format!("Update: {}", avail),
                                p.accent_soft,
                                p.accent,
                            );
                        }
                        status_pill(ui, pkg.display_source(), p.subtle_bg, p.text_secondary);
                    });

                    ui.add_space(12.0);
                    let is_installed = self.is_installed(&pkg.id);
                    ui.horizontal_wrapped(|ui| {
                        if !is_installed {
                            if accent_button(ui, p, "Install Package").clicked() {
                                action_to_queue = Some(OperationKind::Install {
                                    id: pkg.id.clone(),
                                    name: pkg.name.clone(),
                                });
                            }
                        } else {
                            if pkg.has_update()
                                && accent_button(ui, p, "Update Package").clicked()
                            {
                                action_to_queue = Some(OperationKind::Upgrade {
                                    id: pkg.id.clone(),
                                    name: pkg.name.clone(),
                                });
                            }
                            if danger_button(ui, p, "Uninstall").clicked() {
                                confirm_uninstall = true;
                            }
                        }

                        if ui.button("Copy CLI").clicked() {
                            let cli = if is_installed {
                                format!("winget upgrade --id {} --exact", pkg.id)
                            } else {
                                format!("winget install --id {} --exact", pkg.id)
                            };
                            ctx.copy_text(cli.clone());
                            self.status_banner = Some((format!("Copied: {}", cli), false));
                        }
                    });

                    ui.add_space(14.0);
                    ui.separator();
                    ui.add_space(8.0);

                    if self.details_loading_id.as_deref() == Some(pkg.id.as_str()) {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Loading metadata via `winget show`...");
                        });
                    } else if let Some(details) = self.details_cache.get(&pkg.id) {
                        if !details.description.is_empty() {
                            ui.label(
                                RichText::new("Description")
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.label(
                                RichText::new(&details.description)
                                    .size(12.5)
                                    .color(p.text_secondary),
                            );
                            ui.add_space(10.0);
                        }

                        detail_row(ui, p, "Publisher", &details.publisher);
                        detail_row(ui, p, "Latest Version", &details.version);
                        detail_row(ui, p, "License", &details.license);
                        detail_row(ui, p, "Installer Type", &details.installer_type);
                        detail_row(ui, p, "Release Date", &details.release_date);

                        if !details.homepage.is_empty() {
                            ui.add_space(6.0);
                            if ui.link(&details.homepage).clicked() {
                                let _ = open::that(&details.homepage);
                            }
                        }
                        if !details.publisher_url.is_empty()
                            && details.publisher_url != details.homepage
                            && ui.link(&details.publisher_url).clicked()
                        {
                            let _ = open::that(&details.publisher_url);
                        }

                        if !details.tags.is_empty() {
                            ui.add_space(10.0);
                            ui.label(RichText::new("Tags").strong().color(p.text_primary));
                            ui.horizontal_wrapped(|ui| {
                                for tag in &details.tags {
                                    status_pill(ui, tag, p.subtle_bg, p.text_secondary);
                                }
                            });
                        }

                        if !details.raw_output.trim().is_empty() {
                            ui.add_space(10.0);
                            egui::CollapsingHeader::new(format!("Raw `winget show` ({})", details.id))
                                .default_open(false)
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(&details.raw_output)
                                            .monospace()
                                            .size(11.0)
                                            .color(p.text_muted),
                                    );
                                });
                        }
                    } else if let Some(err) = &self.details_error {
                        ui.label(
                            RichText::new(format!("Metadata unavailable: {}", err))
                                .size(12.0)
                                .color(p.text_muted),
                        );
                    }
                });
            });

        if close_inspector {
            self.inspected_pkg = None;
        }
        if let Some(kind) = action_to_queue {
            self.enqueue_job(ctx, kind);
        }
        if confirm_uninstall {
            self.confirm_dialog = Some(ConfirmDialog::Uninstall(vec![(pkg.id, pkg.name)]));
        }
    }

    fn render_console_drawer(&mut self, ctx: &Context, p: &Win11Palette) {
        if !self.show_console_drawer {
            return;
        }

        let mut cancel_active = false;
        let mut launch_terminal: Option<(OperationKind, WingetOptions)> = None;

        egui::TopBottomPanel::bottom("console_drawer")
            .resizable(true)
            .default_height(190.0)
            .min_height(120.0)
            .max_height(380.0)
            .frame(
                egui::Frame::NONE
                    .fill(p.sidebar_bg)
                    .stroke(Stroke::new(1.0_f32, p.card_border))
                    .inner_margin(Margin::symmetric(14, 8)),
            )
            .show(ctx, |ui| {
                let job = self
                    .selected_job_id
                    .and_then(|id| self.jobs.iter().find(|j| j.job_id == id))
                    .or_else(|| self.jobs.last());

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Live Winget Console")
                            .strong()
                            .size(13.0)
                            .color(p.text_primary),
                    );
                    if let Some(j) = job {
                        let (lbl, bg, fg) = match j.status {
                            JobStatus::Pending => ("PENDING", p.subtle_bg, p.text_muted),
                            JobStatus::Running => ("RUNNING", p.accent_soft, p.accent),
                            JobStatus::Succeeded => ("DONE", p.success_soft, p.success),
                            JobStatus::Failed => ("FAILED", p.danger_soft, p.danger),
                            JobStatus::Cancelled => ("CANCELLED", p.warning_soft, p.warning),
                        };
                        status_pill(ui, lbl, bg, fg);
                        if j.status == JobStatus::Running {
                            ui.spinner();
                        }
                        if let Some(elapsed) = j.elapsed_display() {
                            ui.label(
                                RichText::new(elapsed)
                                    .monospace()
                                    .size(11.5)
                                    .color(p.text_muted),
                            );
                        }
                        ui.label(
                            RichText::new(j.kind.title())
                                .size(12.0)
                                .color(p.text_secondary),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("Close").clicked() {
                            self.show_console_drawer = false;
                        }
                        if ui.small_button("Open Full Queue").clicked() {
                            self.active_tab = NavTab::Queue;
                        }
                        if let Some(j) = job {
                            if ui
                                .small_button("Run in Terminal")
                                .on_hover_text(
                                    "Launch interactively in Command Prompt (useful for UAC or OEM installers like Dell/NVIDIA)",
                                )
                                .clicked()
                            {
                                launch_terminal = Some((j.kind.clone(), j.options.clone()));
                            }
                        }
                        if self.active_job_id.is_some()
                            && danger_button(ui, p, "Cancel / Skip").clicked()
                        {
                            cancel_active = true;
                        }
                    });
                });

                if let Some(j) = job {
                    if j.idle_secs() >= 25 {
                        ui.label(
                            RichText::new(format!(
                                "Installer quiet for {}s — check your taskbar for a UAC prompt or hidden installer window, or click Cancel / Skip or Run in Terminal.",
                                j.idle_secs()
                            ))
                            .size(11.5)
                            .color(p.warning),
                        );
                    }
                }
                ui.separator();

                ScrollArea::vertical()
                    .id_salt("bottom_console_scroll")
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        if let Some(j) = job {
                            if j.output_lines.is_empty() {
                                ui.label(
                                    RichText::new(&j.command_preview)
                                        .monospace()
                                        .size(11.5)
                                        .color(p.text_muted),
                                );
                            } else {
                                for line in &j.output_lines {
                                    ui.label(
                                        RichText::new(line)
                                            .monospace()
                                            .size(11.5)
                                            .color(p.text_secondary),
                                    );
                                }
                            }
                        } else {
                            ui.label(
                                RichText::new(
                                    "Console ready. Any install, update, uninstall, or export/import command output will stream here.",
                                )
                                .monospace()
                                .size(11.5)
                                .color(p.text_muted),
                            );
                        }
                    });
            });

        if cancel_active {
            self.cancel_active_job();
        }
        if let Some((kind, opts)) = launch_terminal {
            match launch_in_terminal(&kind, &opts) {
                Ok(()) => {
                    self.status_banner = Some((
                        "Opened interactive Command Prompt for this package.".into(),
                        false,
                    ));
                }
                Err(e) => {
                    self.status_banner = Some((e, true));
                }
            }
        }
    }

    fn render_modals(&mut self, ctx: &Context, p: &Win11Palette) {
        // 1. Winget Options Window
        if self.show_options_window {
            let mut open = self.show_options_window;
            egui::Window::new("Winget Execution Options")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_width(380.0)
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new("Install, Update & Uninstall Flags")
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.add_space(4.0);
                    ui.checkbox(&mut self.options.silent, "Silent mode (--silent)");
                    ui.checkbox(&mut self.options.force, "Force operation (--force)");
                    ui.checkbox(
                        &mut self.options.include_unknown,
                        "Include unknown versions on upgrade (--include-unknown)",
                    );
                    ui.checkbox(
                        &mut self.options.accept_agreements,
                        "Auto-accept package & source agreements",
                    );

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label("Install Scope (--scope):");
                        egui::ComboBox::from_id_salt("install_scope_combo")
                            .selected_text(self.options.scope.label())
                            .show_ui(ui, |ui| {
                                for scope in [
                                    InstallScope::Default,
                                    InstallScope::User,
                                    InstallScope::Machine,
                                ] {
                                    ui.selectable_value(
                                        &mut self.options.scope,
                                        scope,
                                        scope.label(),
                                    );
                                }
                            });
                    });

                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("JSON Export & Import")
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.checkbox(
                        &mut self.options.include_versions_on_export,
                        "Include exact versions on export (--include-versions)",
                    );
                    ui.checkbox(
                        &mut self.options.ignore_unavailable_on_import,
                        "Skip unavailable packages on import (--ignore-unavailable)",
                    );
                });
            self.show_options_window = open;
        }

        // 2. Confirm Uninstall / Update All Modal
        if let Some(dialog) = self.confirm_dialog.clone() {
            let mut dismiss = false;
            let mut confirmed = false;
            let mut queue_individually = false;

            let title = match &dialog {
                ConfirmDialog::Uninstall(items) => {
                    if items.len() == 1 {
                        "Confirm Uninstall"
                    } else {
                        "Confirm Batch Uninstall"
                    }
                }
                ConfirmDialog::UpgradeAll => "Confirm Update All",
            };

            egui::Window::new(title)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .default_width(460.0)
                .show(ctx, |ui| {
                    match &dialog {
                        ConfirmDialog::Uninstall(items) => {
                            ui.label(
                                RichText::new(format!(
                                    "Are you sure you want to uninstall {} package(s)?",
                                    items.len()
                                ))
                                .strong(),
                            );
                            ui.add_space(6.0);
                            ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                                for (id, name) in items {
                                    ui.label(format!("• {} ({})", name, id));
                                }
                            });
                        }
                        ConfirmDialog::UpgradeAll => {
                            ui.label(
                                RichText::new(format!(
                                    "Update {} available package(s)?",
                                    self.updates.len()
                                ))
                                .strong(),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(
                                    "Recommended: Queue Individually so if a heavy OEM installer (like Dell Optimizer) hangs, you can Cancel / Skip just that one package while the rest continue.",
                                )
                                .size(12.0)
                                .color(p.text_secondary),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(format!(
                                    "Native command: {}",
                                    format_command_preview(
                                        &OperationKind::UpgradeAll,
                                        &self.options
                                    )
                                ))
                                .monospace()
                                .size(11.0)
                                .color(p.text_muted),
                            );
                        }
                    }

                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            match &dialog {
                                ConfirmDialog::Uninstall(_) => {
                                    if danger_button(ui, p, "Uninstall Now").clicked() {
                                        confirmed = true;
                                    }
                                }
                                ConfirmDialog::UpgradeAll => {
                                    if !self.updates.is_empty()
                                        && accent_button(
                                            ui,
                                            p,
                                            &format!("Queue Individually ({})", self.updates.len()),
                                        )
                                        .clicked()
                                    {
                                        queue_individually = true;
                                    }
                                    if ui.button("Run `winget upgrade --all`").clicked() {
                                        confirmed = true;
                                    }
                                }
                            }
                            if ui.button("Cancel").clicked() {
                                dismiss = true;
                            }
                        });
                    });
                });

            if queue_individually {
                let targets = self.updates.clone();
                for pkg in targets {
                    self.enqueue_job(
                        ctx,
                        OperationKind::Upgrade {
                            id: pkg.id,
                            name: pkg.name,
                        },
                    );
                }
                self.confirm_dialog = None;
            } else if confirmed {
                match dialog {
                    ConfirmDialog::Uninstall(items) => {
                        for (id, name) in items {
                            self.selected_installed.remove(&id);
                            self.enqueue_job(ctx, OperationKind::Uninstall { id, name });
                        }
                    }
                    ConfirmDialog::UpgradeAll => {
                        self.enqueue_job(ctx, OperationKind::UpgradeAll);
                    }
                }
                self.confirm_dialog = None;
            } else if dismiss {
                self.confirm_dialog = None;
            }
        }

        // 3. Import JSON Preview Modal
        if let Some(mut preview) = self.import_preview.take() {
            let mut keep_open = true;
            let mut run_native_import = false;
            let mut queue_selected_installs = false;

            egui::Window::new("Import Packages from JSON")
                .collapsible(false)
                .resizable(true)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .default_width(500.0)
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new(format!("File: {}", preview.path.display()))
                            .size(12.0)
                            .color(p.text_muted),
                    );
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "{} packages found  |  {} selected",
                                preview.packages.len(),
                                preview.selected_ids.len()
                            ))
                            .strong(),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("None").clicked() {
                                preview.selected_ids.clear();
                            }
                            if ui.small_button("All").clicked() {
                                preview.selected_ids = preview
                                    .packages
                                    .iter()
                                    .map(|pkg| pkg.package_identifier.clone())
                                    .collect();
                            }
                        });
                    });
                    ui.separator();

                    ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                        for pkg in &preview.packages {
                            let mut checked =
                                preview.selected_ids.contains(&pkg.package_identifier);
                            let label = match &pkg.version {
                                Some(v) => format!("{}  ({})", pkg.package_identifier, v),
                                None => pkg.package_identifier.clone(),
                            };
                            if ui.checkbox(&mut checked, label).changed() {
                                if checked {
                                    preview
                                        .selected_ids
                                        .insert(pkg.package_identifier.clone());
                                } else {
                                    preview.selected_ids.remove(&pkg.package_identifier);
                                }
                            }
                        }
                    });

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui
                            .button("Run `winget import` (Full File)")
                            .on_hover_text("Delegates the entire JSON file directly to `winget import -i`")
                            .clicked()
                        {
                            run_native_import = true;
                            keep_open = false;
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let sel_len = preview.selected_ids.len();
                            if sel_len > 0
                                && accent_button(
                                    ui,
                                    p,
                                    &format!("Install Selected ({})", sel_len),
                                )
                                .clicked()
                            {
                                queue_selected_installs = true;
                                keep_open = false;
                            }
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                        });
                    });
                });

            if run_native_import {
                self.enqueue_job(ctx, OperationKind::ImportJson { path: preview.path });
            } else if queue_selected_installs {
                for id in preview.selected_ids {
                    self.enqueue_job(
                        ctx,
                        OperationKind::Install {
                            name: id.clone(),
                            id,
                        },
                    );
                }
            } else if keep_open {
                self.import_preview = Some(preview);
            }
        }
    }

    fn sort_header(&mut self, ui: &mut Ui, label: &str, col: SortColumn) {
        let arrow = if self.sort_col == col {
            if self.sort_asc { " ^" } else { " v" }
        } else {
            ""
        };
        if ui
            .add(
                egui::Label::new(RichText::new(format!("{}{}", label, arrow)).strong())
                    .sense(egui::Sense::click()),
            )
            .clicked()
        {
            if self.sort_col == col {
                self.sort_asc = !self.sort_asc;
            } else {
                self.sort_col = col;
                self.sort_asc = true;
            }
        }
    }
}

fn detail_row(ui: &mut Ui, p: &Win11Palette, label: &str, value: &str) {
    if value.trim().is_empty() {
        return;
    }
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("{}:", label))
                .size(12.0)
                .color(p.text_muted),
        );
        ui.label(
            RichText::new(value)
                .size(12.0)
                .strong()
                .color(p.text_primary),
        );
    });
}

impl eframe::App for WingetDeckApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.process_events(ctx);
        if self.active_job_id.is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        let palette = Win11Palette::for_mode(self.dark_mode);

        self.render_sidebar(ctx, &palette);
        self.render_top_bar(ctx, &palette);
        self.render_console_drawer(ctx, &palette);
        self.render_inspector_panel(ctx, &palette);

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(palette.canvas_bg)
                    .inner_margin(Margin::same(16)),
            )
            .show(ctx, |ui| match self.active_tab {
                NavTab::Overview => self.render_overview(ctx, ui, &palette),
                NavTab::Installed => self.render_installed(ctx, ui, &palette),
                NavTab::Updates => self.render_updates(ctx, ui, &palette),
                NavTab::Discover => self.render_discover(ctx, ui, &palette),
                NavTab::Queue => self.render_queue_view(ui, &palette),
            });

        self.render_modals(ctx, &palette);
    }
}
