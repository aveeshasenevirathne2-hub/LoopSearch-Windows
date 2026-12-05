#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod animation;
mod capture;
mod ocr;
mod overlay;
mod tray;

use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use eframe::egui;
use global_hotkey::{GlobalHotKeyEvent, HotKeyState};
use tray_icon::menu::MenuEvent;
use tray_icon::{MouseButton, TrayIconEvent};

use crate::capture::capture_active_monitor;
use crate::overlay::{OverlayOutcome, OverlayState};
use crate::tray::{TrayController, HOTKEY_PRESETS};

enum AppCommand {
    TriggerOverlay,
    OpenSettings,
    Quit,
}

struct LoopSearchApp {
    tray: TrayController,
    overlay: OverlayState,
    cmd_rx: Receiver<AppCommand>,
    show_settings: bool,
    settings_error: Option<String>,
    should_quit: bool,
}

impl LoopSearchApp {
    fn new(cc: &eframe::CreationContext<'_>, tray: TrayController, cmd_rx: Receiver<AppCommand>) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.window_rounding = egui::Rounding::same(22.0);
        cc.egui_ctx.set_visuals(visuals);

        Self {
            tray,
            overlay: OverlayState::default(),
            cmd_rx,
            show_settings: false,
            settings_error: None,
            should_quit: false,
        }
    }

    fn trigger_capture_and_show(&mut self, ctx: &egui::Context) {
        if self.overlay.active {
            return;
        }
        // Capture the active monitor framebuffer BEFORE showing any window
        match capture_active_monitor() {
            Ok(captured) => {
                let pos = egui::Pos2::new(captured.monitor_x, captured.monitor_y);
                let size = egui::Vec2::new(captured.logical_width, captured.logical_height);

                self.overlay.open_with_capture(ctx, captured);
                self.show_settings = false;

                ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
                ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                ctx.request_repaint();
            }
            Err(err) => {
                eprintln!("LoopSearch capture failed: {err}");
            }
        }
    }

    fn open_settings_window(&mut self, ctx: &egui::Context) {
        self.overlay.reset_hidden();
        self.show_settings = true;
        self.settings_error = None;

        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::Vec2::new(420.0, 320.0)));
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }

    fn hide_window(&mut self, ctx: &egui::Context) {
        self.show_settings = false;
        self.overlay.reset_hidden();
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }

    fn render_settings_modal(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.hide_window(ctx);
            return;
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(egui::Color32::from_rgba_unmultiplied(10, 14, 26, 245))
                    .rounding(egui::Rounding::same(20.0))
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 45),
                    ))
                    .inner_margin(egui::Margin::same(22.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("LoopSearch Settings")
                            .size(18.0)
                            .strong()
                            .color(egui::Color32::from_rgb(244, 247, 255)),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Done").clicked() {
                            self.hide_window(ctx);
                        }
                    });
                });

                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new("Global Trigger Hotkey")
                        .size(12.5)
                        .color(egui::Color32::from_rgba_unmultiplied(214, 226, 248, 200)),
                );
                ui.add_space(8.0);

                let current_idx = self.tray.active_preset_index();
                for (idx, preset) in HOTKEY_PRESETS.iter().enumerate() {
                    let selected = idx == current_idx;
                    let fill = if selected {
                        egui::Color32::from_rgba_unmultiplied(56, 189, 248, 45)
                    } else {
                        egui::Color32::from_rgba_unmultiplied(20, 29, 54, 180)
                    };
                    let stroke = if selected {
                        egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(56, 189, 248))
                    } else {
                        egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 28))
                    };

                    let btn = egui::Button::new(
                        egui::RichText::new(preset.label)
                            .size(13.0)
                            .color(egui::Color32::from_rgb(244, 247, 255)),
                    )
                    .min_size(egui::Vec2::new(ui.available_width(), 36.0))
                    .fill(fill)
                    .stroke(stroke)
                    .rounding(egui::Rounding::same(12.0));

                    if ui.add(btn).clicked() && !selected {
                        match self.tray.set_hotkey_preset(idx) {
                            Ok(()) => self.settings_error = None,
                            Err(err) => self.settings_error = Some(err),
                        }
                    }
                    ui.add_space(6.0);
                }

                if let Some(err) = &self.settings_error {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(err)
                            .size(12.0)
                            .color(egui::Color32::from_rgb(248, 113, 113)),
                    );
                }
            });
    }
}

impl eframe::App for LoopSearchApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Intercept OS close requests so the app stays resident in the tray unless Quit was clicked
        if ctx.input(|i| i.viewport().close_requested()) && !self.should_quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide_window(ctx);
        }

        while let Ok(cmd) = self.cmd_rx.try_recv() {
            match cmd {
                AppCommand::TriggerOverlay => self.trigger_capture_and_show(ctx),
                AppCommand::OpenSettings => self.open_settings_window(ctx),
                AppCommand::Quit => {
                    self.should_quit = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }

        if self.overlay.active {
            if let OverlayOutcome::ShouldHide = self.overlay.update(ctx) {
                self.hide_window(ctx);
            }
        } else if self.show_settings {
            self.render_settings_modal(ctx);
        } else {
            // Keep background event polling responsive with near-zero CPU when hidden
            ctx.request_repaint_after(Duration::from_millis(40));
        }
    }
}

fn main() -> eframe::Result<()> {
    let tray = TrayController::new(0).expect("failed to initialize system tray and hotkey");
    let trigger_id = tray.trigger_id.clone();
    let settings_id = tray.settings_id.clone();
    let quit_id = tray.quit_id.clone();
    let initial_hotkey_id = tray.active_hotkey_id();

    let (cmd_tx, cmd_rx) = mpsc::channel::<AppCommand>();

    let tx_hotkey = cmd_tx.clone();
    GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
        if event.state == HotKeyState::Pressed {
            let _ = initial_hotkey_id; // Hotkey manager only registers our single active hotkey
            let _ = tx_hotkey.send(AppCommand::TriggerOverlay);
        }
    }));

    let tx_menu = cmd_tx.clone();
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        if event.id == trigger_id {
            let _ = tx_menu.send(AppCommand::TriggerOverlay);
        } else if event.id == settings_id {
            let _ = tx_menu.send(AppCommand::OpenSettings);
        } else if event.id == quit_id {
            let _ = tx_menu.send(AppCommand::Quit);
        }
    }));

    let tx_tray = cmd_tx;
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            ..
        } = event
        {
            let _ = tx_tray.send(AppCommand::TriggerOverlay);
        }
    }));

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("LoopSearch")
            .with_decorations(false)
            .with_transparent(true)
            .with_visible(false)
            .with_taskbar(false)
            .with_always_on_top(),
        ..Default::default()
    };

    eframe::run_native(
        "LoopSearch",
        native_options,
        Box::new(move |cc| Ok(Box::new(LoopSearchApp::new(cc, tray, cmd_rx)))),
    )
}
