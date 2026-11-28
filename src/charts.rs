// Copyright (c) 2026 Sudesh
// SPDX-License-Identifier: MIT

use crate::models::WingetPackage;
use crate::theme::{card_frame, Win11Palette};
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, Vec2};
use std::collections::BTreeMap;
use std::f32::consts::TAU;

/// Renders a clickable KPI metric card with a colored accent indicator bar.
pub fn kpi_card(
    ui: &mut egui::Ui,
    p: &Win11Palette,
    title: &str,
    value: &str,
    subtitle: &str,
    accent: Color32,
) -> egui::Response {
    let desired = Vec2::new(ui.available_width(), 92.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let bg = if response.hovered() {
            p.card_hover_bg
        } else {
            p.card_bg
        };
        let border = if response.hovered() {
            accent
        } else {
            p.card_border
        };

        painter.rect(
            rect,
            CornerRadius::same(8),
            bg,
            Stroke::new(1.0_f32, border),
            egui::StrokeKind::Inside,
        );

        // Left Fluent accent strip
        let strip = Rect::from_min_size(
            Pos2::new(rect.left() + 1.0, rect.top() + 14.0),
            Vec2::new(3.5, rect.height() - 28.0),
        );
        painter.rect_filled(strip, CornerRadius::same(2), accent);

        painter.text(
            Pos2::new(rect.left() + 16.0, rect.top() + 14.0),
            Align2::LEFT_TOP,
            title,
            FontId::proportional(12.0),
            p.text_secondary,
        );

        painter.text(
            Pos2::new(rect.left() + 16.0, rect.top() + 34.0),
            Align2::LEFT_TOP,
            value,
            FontId::proportional(26.0),
            p.text_primary,
        );

        painter.text(
            Pos2::new(rect.left() + 16.0, rect.bottom() - 14.0),
            Align2::LEFT_BOTTOM,
            subtitle,
            FontId::proportional(11.5),
            p.text_muted,
        );
    }

    response
}

/// Renders an Update Health ring/donut visualization with legend.
pub fn update_health_donut(
    ui: &mut egui::Ui,
    p: &Win11Palette,
    installed: &[WingetPackage],
) {
    let total = installed.len();
    let updatable = installed.iter().filter(|pkg| pkg.has_update()).count();
    let unknown_ver = installed
        .iter()
        .filter(|pkg| {
            !pkg.has_update()
                && (pkg.version.eq_ignore_ascii_case("unknown") || pkg.version.trim().is_empty())
        })
        .count();
    let up_to_date = total.saturating_sub(updatable + unknown_ver);

    card_frame(p).show(ui, |ui| {
        ui.label(
            egui::RichText::new("Update Health")
                .size(15.0)
                .strong()
                .color(p.text_primary),
        );
        ui.label(
            egui::RichText::new("Breakdown of installed packages by update status")
                .size(11.5)
                .color(p.text_muted),
        );
        ui.add_space(10.0);

        ui.horizontal(|ui| {
            let size = Vec2::splat(146.0);
            let (rect, _resp) = ui.allocate_exact_size(size, Sense::hover());
            let painter = ui.painter();
            let center = rect.center();
            let radius = 56.0;
            let stroke_width = 16.0_f32;

            let segments = [
                ("Up to date", up_to_date, p.success),
                ("Updates available", updatable, p.accent),
                ("Unknown version", unknown_ver, p.warning),
            ];

            if total == 0 {
                painter.circle_stroke(center, radius, Stroke::new(stroke_width, p.card_border));
            } else {
                let mut start_angle = -TAU / 4.0;
                for &(_, count, color) in &segments {
                    if count == 0 {
                        continue;
                    }
                    let frac = count as f32 / total as f32;
                    let sweep = frac * TAU;
                    paint_arc(
                        painter,
                        center,
                        radius,
                        start_angle,
                        start_angle + sweep,
                        Stroke::new(stroke_width, color),
                    );
                    start_angle += sweep;
                }
            }

            let pct = if total > 0 {
                ((up_to_date as f32 / total as f32) * 100.0).round() as usize
            } else {
                100
            };
            painter.text(
                Pos2::new(center.x, center.y - 8.0),
                Align2::CENTER_CENTER,
                format!("{}%", pct),
                FontId::proportional(22.0),
                p.text_primary,
            );
            painter.text(
                Pos2::new(center.x, center.y + 13.0),
                Align2::CENTER_CENTER,
                "current",
                FontId::proportional(11.5),
                p.text_muted,
            );

            ui.add_space(16.0);

            ui.vertical(|ui| {
                ui.add_space(16.0);
                for &(label, count, color) in &segments {
                    let seg_pct = if total > 0 {
                        (count as f32 / total as f32) * 100.0
                    } else {
                        0.0
                    };
                    ui.horizontal(|ui| {
                        let (dot_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                        ui.painter()
                            .circle_filled(dot_rect.center(), 4.5, color);
                        ui.label(
                            egui::RichText::new(label)
                                .size(12.5)
                                .color(p.text_secondary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new(format!("{} ({:.0}%)", count, seg_pct))
                                    .size(12.5)
                                    .strong()
                                    .color(p.text_primary),
                            );
                        });
                    });
                    ui.add_space(8.0);
                }
            });
        });
    });
}

/// Renders a horizontal bar chart showing package counts by Winget source (`winget`, `msstore`, `local`).
pub fn source_distribution_chart(
    ui: &mut egui::Ui,
    p: &Win11Palette,
    installed: &[WingetPackage],
) {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for pkg in installed {
        *counts.entry(pkg.display_source().to_string()).or_insert(0) += 1;
    }
    let mut rows: Vec<(String, usize)> = counts.into_iter().collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let colors = [p.accent, p.purple, p.teal, p.warning, p.success];
    horizontal_bar_card(
        ui,
        p,
        "Packages by Source",
        "Distribution across Winget, Microsoft Store, and local registry entries",
        &rows,
        installed.len(),
        &colors,
    );
}

/// Renders a horizontal bar chart of the top vendor/publisher namespaces (from Package ID prefixes).
pub fn top_namespaces_chart(
    ui: &mut egui::Ui,
    p: &Win11Palette,
    installed: &[WingetPackage],
) {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for pkg in installed {
        *counts.entry(pkg.namespace()).or_insert(0) += 1;
    }
    let mut rows: Vec<(String, usize)> = counts.into_iter().collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    rows.truncate(7);

    let colors = [p.accent, p.teal, p.purple, p.success, p.warning, p.danger];
    horizontal_bar_card(
        ui,
        p,
        "Top Publishers & Namespaces",
        "Most common package ecosystems detected on this Windows 11 system",
        &rows,
        installed.len(),
        &colors,
    );
}

fn horizontal_bar_card(
    ui: &mut egui::Ui,
    p: &Win11Palette,
    title: &str,
    subtitle: &str,
    rows: &[(String, usize)],
    total: usize,
    palette: &[Color32],
) {
    card_frame(p).show(ui, |ui| {
        ui.label(
            egui::RichText::new(title)
                .size(15.0)
                .strong()
                .color(p.text_primary),
        );
        ui.label(
            egui::RichText::new(subtitle)
                .size(11.5)
                .color(p.text_muted),
        );
        ui.add_space(10.0);

        if rows.is_empty() {
            ui.label(
                egui::RichText::new("No package data loaded yet.")
                    .size(12.5)
                    .color(p.text_muted),
            );
            return;
        }

        let max_val = rows.iter().map(|(_, c)| *c).max().unwrap_or(1).max(1) as f32;

        for (i, (label, count)) in rows.iter().enumerate() {
            let color = palette[i % palette.len()];
            let pct = if total > 0 {
                (*count as f32 / total as f32) * 100.0
            } else {
                0.0
            };

            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(label)
                        .size(12.5)
                        .color(p.text_primary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(format!("{} ({:.0}%)", count, pct))
                            .size(12.0)
                            .color(p.text_secondary),
                    );
                });
            });

            let bar_height = 8.0;
            let width = ui.available_width().max(40.0);
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(width, bar_height), Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(rect, CornerRadius::same(4), p.subtle_bg);

            let fill_w = (width * (*count as f32 / max_val)).max(6.0);
            let fill_rect = Rect::from_min_size(rect.min, Vec2::new(fill_w, bar_height));
            painter.rect_filled(fill_rect, CornerRadius::same(4), color);

            ui.add_space(6.0);
        }
    });
}

fn paint_arc(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    start_angle: f32,
    end_angle: f32,
    stroke: Stroke,
) {
    let steps = ((end_angle - start_angle).abs() * 24.0).ceil().max(4.0) as usize;
    let mut points = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let angle = start_angle + t * (end_angle - start_angle);
        points.push(Pos2::new(
            center.x + radius * angle.cos(),
            center.y + radius * angle.sin(),
        ));
    }
    painter.add(egui::Shape::line(points, stroke));
}
