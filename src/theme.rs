// Copyright (c) 2026 Sudesh
// SPDX-License-Identifier: MIT

use egui::{Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, Margin, Stroke, TextStyle, Visuals};
use std::sync::Arc;

/// Windows 11 Fluent-inspired semantic color palette.
#[derive(Debug, Clone, Copy)]
pub struct Win11Palette {
    pub canvas_bg: Color32,
    pub sidebar_bg: Color32,
    pub card_bg: Color32,
    pub card_hover_bg: Color32,
    pub card_border: Color32,
    pub subtle_bg: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    pub accent_soft: Color32,
    pub success: Color32,
    pub success_soft: Color32,
    pub warning: Color32,
    pub warning_soft: Color32,
    pub danger: Color32,
    pub danger_soft: Color32,
    pub purple: Color32,
    pub teal: Color32,
}

impl Win11Palette {
    pub fn dark() -> Self {
        Self {
            canvas_bg: Color32::from_rgb(28, 28, 30),
            sidebar_bg: Color32::from_rgb(32, 32, 36),
            card_bg: Color32::from_rgb(41, 41, 45),
            card_hover_bg: Color32::from_rgb(50, 50, 56),
            card_border: Color32::from_rgb(60, 60, 66),
            subtle_bg: Color32::from_rgb(35, 35, 39),
            text_primary: Color32::from_rgb(245, 245, 247),
            text_secondary: Color32::from_rgb(196, 198, 206),
            text_muted: Color32::from_rgb(138, 141, 152),
            accent: Color32::from_rgb(96, 205, 255),        // Win11 Dark Mode Accent Blue
            accent_text: Color32::from_rgb(12, 24, 34),
            accent_soft: Color32::from_rgba_unmultiplied(96, 205, 255, 28),
            success: Color32::from_rgb(108, 203, 95),       // Win11 Fluent Success Green
            success_soft: Color32::from_rgba_unmultiplied(108, 203, 95, 28),
            warning: Color32::from_rgb(252, 225, 0),        // Win11 Fluent Caution Yellow
            warning_soft: Color32::from_rgba_unmultiplied(252, 225, 0, 26),
            danger: Color32::from_rgb(255, 153, 164),       // Win11 Fluent Critical Red
            danger_soft: Color32::from_rgba_unmultiplied(255, 153, 164, 28),
            purple: Color32::from_rgb(180, 142, 255),
            teal: Color32::from_rgb(76, 194, 185),
        }
    }

    pub fn light() -> Self {
        Self {
            canvas_bg: Color32::from_rgb(243, 243, 243),    // Win11 Mica Light Base
            sidebar_bg: Color32::from_rgb(238, 238, 240),
            card_bg: Color32::from_rgb(252, 252, 253),
            card_hover_bg: Color32::from_rgb(246, 247, 250),
            card_border: Color32::from_rgb(225, 226, 230),
            subtle_bg: Color32::from_rgb(245, 246, 248),
            text_primary: Color32::from_rgb(26, 26, 28),
            text_secondary: Color32::from_rgb(82, 85, 94),
            text_muted: Color32::from_rgb(124, 128, 138),
            accent: Color32::from_rgb(0, 103, 192),         // Win11 Light Mode Accent Blue
            accent_text: Color32::WHITE,
            accent_soft: Color32::from_rgba_unmultiplied(0, 103, 192, 24),
            success: Color32::from_rgb(15, 123, 15),
            success_soft: Color32::from_rgba_unmultiplied(15, 123, 15, 22),
            warning: Color32::from_rgb(157, 93, 0),
            warning_soft: Color32::from_rgba_unmultiplied(157, 93, 0, 22),
            danger: Color32::from_rgb(196, 43, 28),
            danger_soft: Color32::from_rgba_unmultiplied(196, 43, 28, 22),
            purple: Color32::from_rgb(116, 77, 169),
            teal: Color32::from_rgb(0, 130, 114),
        }
    }

    pub fn for_mode(dark_mode: bool) -> Self {
        if dark_mode {
            Self::dark()
        } else {
            Self::light()
        }
    }
}

/// Loads native Windows 11 fonts (`Segoe UI Variable` / `Segoe UI` and `Cascadia Mono` / `Consolas`)
/// when available so the app feels crisp and native on Windows 11.
pub fn configure_win11_fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();

    let proportional_candidates = [
        r"C:\Windows\Fonts\SegUIVar.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
    ];
    for path in proportional_candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("win11_ui".to_owned(), Arc::new(FontData::from_owned(bytes)));
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "win11_ui".to_owned());
            break;
        }
    }

    // Add Segoe UI Symbol as fallback for clean monochrome UI glyphs
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\seguisym.ttf") {
        fonts.font_data.insert(
            "win11_sym".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .push("win11_sym".to_owned());
    }

    let mono_candidates = [
        r"C:\Windows\Fonts\CascadiaMono.ttf",
        r"C:\Windows\Fonts\consola.ttf",
    ];
    for path in mono_candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(
                "win11_mono".to_owned(),
                Arc::new(FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .insert(0, "win11_mono".to_owned());
            break;
        }
    }

    ctx.set_fonts(fonts);
}

/// Applies the Windows 11 Fluent visual styling to the egui Context.
pub fn apply_win11_theme(ctx: &Context, dark_mode: bool) -> Win11Palette {
    let p = Win11Palette::for_mode(dark_mode);
    let mut visuals = if dark_mode {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.window_fill = p.card_bg;
    visuals.panel_fill = p.canvas_bg;
    visuals.faint_bg_color = p.subtle_bg;
    visuals.extreme_bg_color = if dark_mode {
        Color32::from_rgb(20, 20, 23)
    } else {
        Color32::from_rgb(255, 255, 255)
    };
    visuals.override_text_color = Some(p.text_primary);
    visuals.selection.bg_fill = p.accent_soft;
    visuals.selection.stroke = Stroke::new(1.0_f32, p.accent);
    visuals.hyperlink_color = p.accent;
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.window_stroke = Stroke::new(1.0_f32, p.card_border);

    let radius = CornerRadius::same(6);
    visuals.widgets.noninteractive.bg_fill = p.card_bg;
    visuals.widgets.noninteractive.weak_bg_fill = p.subtle_bg;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.card_border);
    visuals.widgets.noninteractive.corner_radius = radius;

    visuals.widgets.inactive.bg_fill = p.card_bg;
    visuals.widgets.inactive.weak_bg_fill = p.card_bg;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.card_border);
    visuals.widgets.inactive.corner_radius = radius;

    visuals.widgets.hovered.bg_fill = p.card_hover_bg;
    visuals.widgets.hovered.weak_bg_fill = p.card_hover_bg;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.accent);
    visuals.widgets.hovered.corner_radius = radius;

    visuals.widgets.active.bg_fill = p.accent_soft;
    visuals.widgets.active.weak_bg_fill = p.accent_soft;
    visuals.widgets.active.bg_stroke = Stroke::new(1.2_f32, p.accent);
    visuals.widgets.active.corner_radius = radius;

    let mut style = (*ctx.style()).clone();
    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.interact_size.y = 28.0;
    style.text_styles.insert(
        TextStyle::Heading,
        egui::FontId::new(20.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Body,
        egui::FontId::new(13.5, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Button,
        egui::FontId::new(13.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Small,
        egui::FontId::new(11.5, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        egui::FontId::new(12.0, FontFamily::Monospace),
    );

    ctx.set_style(style);
    p
}

/// Renders a Windows 11 elevated card container.
pub fn card_frame(p: &Win11Palette) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.card_bg)
        .stroke(Stroke::new(1.0_f32, p.card_border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(14))
}

/// Renders a crisp rounded pill badge.
pub fn status_pill(ui: &mut egui::Ui, text: &str, bg: Color32, fg: Color32) {
    egui::Frame::NONE
        .fill(bg)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(text)
                    .size(11.5)
                    .strong()
                    .color(fg),
            );
        });
}

/// Renders a primary Windows 11 Fluent accent button.
pub fn accent_button(ui: &mut egui::Ui, p: &Win11Palette, label: &str) -> egui::Response {
    let btn = egui::Button::new(
        egui::RichText::new(label)
            .strong()
            .color(p.accent_text),
    )
    .fill(p.accent)
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(6));
    ui.add(btn)
}

/// Renders a soft tinted danger button (for uninstall actions).
pub fn danger_button(ui: &mut egui::Ui, p: &Win11Palette, label: &str) -> egui::Response {
    let btn = egui::Button::new(egui::RichText::new(label).color(p.danger))
        .fill(p.danger_soft)
        .stroke(Stroke::new(1.0_f32, p.danger.gamma_multiply(0.45)))
        .corner_radius(CornerRadius::same(6));
    ui.add(btn)
}
