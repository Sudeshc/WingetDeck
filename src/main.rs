// Copyright (c) 2026 Sudesh
// SPDX-License-Identifier: MIT

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod charts;
mod models;
mod parser;
mod theme;
mod winget;

use app::WingetDeckApp;
use egui::{IconData, ViewportBuilder};

fn build_app_icon() -> IconData {
    let size = 32usize;
    let mut rgba = vec![0u8; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let idx = (y * size + x) * 4;
            // Rounded Windows 11 blue tile with a crisp stylized white package box
            let dx = (x as f32 - 15.5).abs();
            let dy = (y as f32 - 15.5).abs();
            let in_tile = dx <= 14.0 && dy <= 14.0 && !(dx > 11.0 && dy > 11.0 && (dx - 11.0).hypot(dy - 11.0) > 3.0);

            if !in_tile {
                rgba[idx..idx + 4].copy_from_slice(&[0, 0, 0, 0]);
                continue;
            }

            // Subtle vertical gradient in Win11 Fluent Blue
            let r = 0u8;
            let g = (120 + (y * 2)) as u8;
            let b = (212 + y) as u8;

            // Inner white geometric "package cube" mark
            let on_box_border = ((9..=22).contains(&x) && (y == 9 || y == 22))
                || ((9..=22).contains(&y) && (x == 9 || x == 22))
                || (y == 14 && (9..=22).contains(&x))
                || ((x == 15 || x == 16) && (14..=22).contains(&y));

            if on_box_border {
                rgba[idx..idx + 4].copy_from_slice(&[245, 250, 255, 255]);
            } else {
                rgba[idx..idx + 4].copy_from_slice(&[r, g, b, 255]);
            }
        }
    }
    IconData {
        rgba,
        width: size as u32,
        height: size as u32,
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("WingetDeck — Windows 11 Package Manager")
            .with_inner_size([1240.0, 780.0])
            .with_min_inner_size([920.0, 600.0])
            .with_icon(build_app_icon()),
        ..Default::default()
    };

    eframe::run_native(
        "WingetDeck",
        options,
        Box::new(|cc| Ok(Box::new(WingetDeckApp::new(cc)))),
    )
}
