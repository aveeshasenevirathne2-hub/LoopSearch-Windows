use std::sync::mpsc::Receiver;
use std::time::Instant;

use arboard::{Clipboard, ImageData};
use egui::epaint::Vertex;
use egui::{
    Align2, Color32, FontId, Id, Mesh, Pos2, Rect, Rounding, Sense, Stroke, TextureHandle,
    TextureOptions, Ui, Vec2,
};

use crate::animation::{
    compute_selection_rect, cubic_ease_in, cubic_ease_out, loop_gradient_color,
    smooth_lasso_points, Spring1D, SpringRect,
};
use crate::capture::CapturedScreen;
use crate::ocr::{spawn_ocr_task, OcrResultMessage, OcrState};

const ENTRY_DURATION_SECS: f32 = 0.24;
const DISMISS_DURATION_SECS: f32 = 0.14;
const COPIED_AUTO_CLOSE_SECS: f32 = 0.35;
const MIN_SELECTION_PX: f32 = 16.0;

pub enum OverlayOutcome {
    None,
    ShouldHide,
}

pub struct OverlayState {
    pub active: bool,
    pub screen: Option<CapturedScreen>,
    pub texture: Option<TextureHandle>,
    opened_at: Instant,
    dismiss_started_at: Option<Instant>,
    copied_at: Option<Instant>,
    raw_points: Vec<Pos2>,
    is_dragging: bool,
    selection_rect: Option<Rect>,
    spring_rect: SpringRect,
    pill_scale: Spring1D,
    pill_slide: Spring1D,
    pill_alpha: f32,
    ocr_state: OcrState,
    ocr_rx: Option<Receiver<OcrResultMessage>>,
    ocr_generation: u64,
    toast: Option<(String, Instant)>,
    last_frame: Instant,
}

impl Default for OverlayState {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            active: false,
            screen: None,
            texture: None,
            opened_at: now,
            dismiss_started_at: None,
            copied_at: None,
            raw_points: Vec::new(),
            is_dragging: false,
            selection_rect: None,
            spring_rect: SpringRect::new(Rect::NOTHING, 420.0, 34.0),
            pill_scale: Spring1D::new(0.94, 460.0, 32.0),
            pill_slide: Spring1D::new(14.0, 460.0, 32.0),
            pill_alpha: 0.0,
            ocr_state: OcrState::Idle,
            ocr_rx: None,
            ocr_generation: 0,
            toast: None,
            last_frame: now,
        }
    }
}

impl OverlayState {
    pub fn open_with_capture(&mut self, ctx: &egui::Context, capture: CapturedScreen) {
        let image = capture.to_egui_image();
        let texture = ctx.load_texture("loopsearch_frozen_screen", image, TextureOptions::LINEAR);
        let now = Instant::now();

        self.active = true;
        self.screen = Some(capture);
        self.texture = Some(texture);
        self.opened_at = now;
        self.dismiss_started_at = None;
        self.copied_at = None;
        self.raw_points.clear();
        self.is_dragging = false;
        self.selection_rect = None;
        self.spring_rect.snap(Rect::NOTHING);
        self.pill_scale.snap(0.94);
        self.pill_slide.snap(14.0);
        self.pill_alpha = 0.0;
        self.ocr_state = OcrState::Idle;
        self.ocr_rx = None;
        self.ocr_generation = self.ocr_generation.wrapping_add(1);
        self.toast = None;
        self.last_frame = now;
    }

    pub fn begin_dismiss(&mut self) {
        if self.active && self.dismiss_started_at.is_none() {
            self.dismiss_started_at = Some(Instant::now());
        }
    }

    pub fn reset_hidden(&mut self) {
        self.active = false;
        self.texture = None;
        self.screen = None;
        self.raw_points.clear();
        self.is_dragging = false;
        self.selection_rect = None;
        self.ocr_rx = None;
        self.ocr_state = OcrState::Idle;
        self.dismiss_started_at = None;
        self.copied_at = None;
    }

    pub fn update(&mut self, ctx: &egui::Context) -> OverlayOutcome {
        if !self.active {
            return OverlayOutcome::None;
        }

        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().clamp(0.001, 0.05);
        self.last_frame = now;

        // Poll OCR background thread
        if let Some(rx) = &self.ocr_rx {
            if let Ok(msg) = rx.try_recv() {
                if msg.generation == self.ocr_generation {
                    self.ocr_state = match msg.outcome {
                        Ok(text) => OcrState::Ready(text),
                        Err(err) => OcrState::Failed(err),
                    };
                    self.ocr_rx = None;
                }
            }
        }

        // Auto-close after "Copied ✓"
        if let Some(copied_at) = self.copied_at {
            if now.duration_since(copied_at).as_secs_f32() >= COPIED_AUTO_CLOSE_SECS {
                self.begin_dismiss();
            }
        }

        // Compute entry/dismiss alpha
        let entry_t = (now.duration_since(self.opened_at).as_secs_f32() / ENTRY_DURATION_SECS)
            .clamp(0.0, 1.0);
        let mut master_alpha = cubic_ease_out(entry_t);

        if let Some(dismiss_at) = self.dismiss_started_at {
            let dt_dismiss =
                (now.duration_since(dismiss_at).as_secs_f32() / DISMISS_DURATION_SECS).clamp(0.0, 1.0);
            master_alpha *= 1.0 - cubic_ease_in(dt_dismiss);
            if dt_dismiss >= 1.0 {
                self.reset_hidden();
                return OverlayOutcome::ShouldHide;
            }
        }

        // Global Esc / right-click dismissal
        if ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.pointer.secondary_clicked()) {
            self.begin_dismiss();
        }

        let screen_rect = ctx.screen_rect();
        let pixels_per_point = ctx.pixels_per_point();

        // Advance springs
        let mut animating = entry_t < 1.0 || self.dismiss_started_at.is_some();
        if self.selection_rect.is_some() {
            animating |= self.spring_rect.step(dt);
            animating |= self.pill_scale.step(dt);
            animating |= self.pill_slide.step(dt);
            let target_alpha = 1.0;
            self.pill_alpha += (target_alpha - self.pill_alpha) * (1.0 - (-18.0 * dt).exp());
            if (1.0 - self.pill_alpha).abs() > 0.005 {
                animating = true;
            } else {
                self.pill_alpha = 1.0;
            }
        }

        // Keep 60/120fps motion alive while active (edge glow + corner breathing + springs)
        ctx.request_repaint();

        let mut pill_rect_drawn: Option<Rect> = None;

        egui::CentralPanel::default()
            .frame(egui::Frame::none())
            .show(ctx, |ui| {
                let painter = ui.painter().clone();

                // 1. Frozen screenshot background
                if let Some(tex) = &self.texture {
                    painter.image(
                        tex.id(),
                        screen_rect,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }

                // 2. Dark translucent Liquid Glass backdrop
                let backdrop_alpha = (145.0 * master_alpha).round() as u8;
                painter.rect_filled(
                    screen_rect,
                    0.0,
                    Color32::from_rgba_unmultiplied(8, 12, 20, backdrop_alpha),
                );

                // 3. Apple Intelligence / Circle-to-Search edge glow pulse
                self.paint_screen_edge_glow(ctx, &painter, screen_rect, master_alpha, now);

                // 4. Full-brightness undimmed cutout window inside spring-animated rounded rect
                let active_cutout = if self.selection_rect.is_some() {
                    let r = self.spring_rect.rect();
                    if r.width() >= 2.0 && r.height() >= 2.0 {
                        if let Some(tex) = &self.texture {
                            paint_rounded_textured_rect(
                                &painter,
                                tex.id(),
                                r,
                                screen_rect,
                                16.0,
                                master_alpha,
                            );
                        }
                        self.paint_selection_border(&painter, r, master_alpha, now);
                        Some(r)
                    } else {
                        None
                    }
                } else {
                    None
                };

                // 5. Glowing freehand lasso while dragging (or fading out right after release)
                if !self.raw_points.is_empty() && (self.is_dragging || animating) {
                    let lasso_alpha = if self.is_dragging {
                        master_alpha
                    } else {
                        master_alpha * (1.0 - self.pill_alpha).clamp(0.0, 1.0)
                    };
                    if lasso_alpha > 0.02 {
                        paint_glowing_lasso(&painter, &self.raw_points, lasso_alpha);
                    }
                }

                // 6. Floating Liquid Glass Action Pill
                if let Some(cutout) = active_cutout {
                    pill_rect_drawn = Some(self.paint_action_pill(
                        ui,
                        ctx,
                        screen_rect,
                        cutout,
                        pixels_per_point,
                        master_alpha,
                    ));
                }

                // 7. Pointer interaction for drawing lasso & click-outside dismissal
                let pointer_response = ui.interact(
                    screen_rect,
                    Id::new("loopsearch_canvas_interact"),
                    Sense::click_and_drag(),
                );

                if pointer_response.drag_started() {
                    if let Some(pos) = pointer_response.interact_pointer_pos() {
                        // Start a fresh lasso if clicking outside the pill
                        let inside_pill = pill_rect_drawn.map_or(false, |pr| pr.contains(pos));
                        if !inside_pill {
                            self.is_dragging = true;
                            self.raw_points.clear();
                            self.raw_points.push(pos);
                            self.selection_rect = None;
                            self.ocr_state = OcrState::Idle;
                            self.ocr_rx = None;
                            self.copied_at = None;
                            self.pill_alpha = 0.0;
                        }
                    }
                } else if pointer_response.dragged() && self.is_dragging {
                    if let Some(pos) = ctx.pointer_interact_pos() {
                        let should_push = self
                            .raw_points
                            .last()
                            .map_or(true, |last| last.distance(pos) >= 2.5);
                        if should_push {
                            self.raw_points.push(pos);
                        }
                    }
                } else if pointer_response.drag_stopped() && self.is_dragging {
                    self.is_dragging = false;
                    if self.raw_points.len() >= 2 {
                        let target =
                            compute_selection_rect(&self.raw_points, screen_rect, MIN_SELECTION_PX);
                        let raw_bounds = compute_selection_rect(&self.raw_points, screen_rect, 4.0);
                        self.spring_rect.snap(raw_bounds);
                        self.spring_rect.set_target(target);
                        self.selection_rect = Some(target);
                        self.pill_scale.snap(0.94);
                        self.pill_scale.target = 1.0;
                        self.pill_slide.snap(14.0);
                        self.pill_slide.target = 0.0;
                        self.pill_alpha = 0.0;

                        self.trigger_ocr(ctx, target, pixels_per_point);
                    } else {
                        self.raw_points.clear();
                    }
                } else if pointer_response.clicked() && !self.is_dragging {
                    if let Some(pos) = pointer_response.interact_pointer_pos() {
                        let in_cutout = active_cutout.map_or(false, |r| r.contains(pos));
                        let in_pill = pill_rect_drawn.map_or(false, |r| r.contains(pos));
                        if !in_cutout && !in_pill {
                            self.begin_dismiss();
                        }
                    }
                }

                // Subtle hint when no selection has been drawn yet
                if self.selection_rect.is_none() && !self.is_dragging {
                    let hint_alpha = (180.0 * master_alpha).round() as u8;
                    painter.text(
                        Pos2::new(screen_rect.center().x, screen_rect.top() + 34.0),
                        Align2::CENTER_CENTER,
                        "Circle anything on screen  •  Esc or Right-Click to close",
                        FontId::proportional(13.0),
                        Color32::from_rgba_unmultiplied(232, 240, 255, hint_alpha),
                    );
                }
            });

        OverlayOutcome::None
    }

    fn trigger_ocr(&mut self, ctx: &egui::Context, logical_rect: Rect, pixels_per_point: f32) {
        let Some(screen) = &self.screen else {
            return;
        };
        let cropped = screen.crop_logical_rect(logical_rect, pixels_per_point);
        self.ocr_generation = self.ocr_generation.wrapping_add(1);
        self.ocr_state = OcrState::Running;
        self.ocr_rx = Some(spawn_ocr_task(cropped, self.ocr_generation, ctx.clone()));
    }

    fn paint_screen_edge_glow(
        &self,
        ctx: &egui::Context,
        painter: &egui::Painter,
        screen_rect: Rect,
        master_alpha: f32,
        now: Instant,
    ) {
        let t = now.duration_since(self.opened_at).as_secs_f32();
        let pulse_target = 0.5 + 0.5 * (t * 2.4).sin();
        let pulse = ctx.animate_value_with_time(Id::new("edge_glow_pulse"), pulse_target, 0.12);

        let layers = [(18.0, 14.0), (10.0, 26.0), (4.0, 52.0)];
        for (width, base_alpha) in layers {
            let alpha = ((base_alpha + pulse * 18.0) * master_alpha).clamp(0.0, 255.0) as u8;
            let color = loop_gradient_color((t * 0.25).fract(), alpha);
            painter.rect_stroke(
                screen_rect.shrink(width * 0.35),
                0.0,
                Stroke::new(width, color),
            );
        }
    }

    fn paint_selection_border(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        master_alpha: f32,
        now: Instant,
    ) {
        let t = now.duration_since(self.opened_at).as_secs_f32();
        let breathe = 0.5 + 0.5 * (t * 2.8).sin();

        // Soft outer cyan glow
        let glow_alpha = ((28.0 + 18.0 * breathe) * master_alpha).round() as u8;
        painter.rect_stroke(
            rect.expand(3.0),
            18.0,
            Stroke::new(6.0_f32, Color32::from_rgba_unmultiplied(56, 189, 248, glow_alpha)),
        );

        // 1.5px specular inner highlight
        let rim_alpha = (90.0 * master_alpha).round() as u8;
        painter.rect_stroke(
            rect,
            16.0,
            Stroke::new(1.5_f32, Color32::from_rgba_unmultiplied(255, 255, 255, rim_alpha)),
        );

        // Minimalist breathing rounded corner brackets
        let bracket_alpha = ((175.0 + 65.0 * breathe) * master_alpha).round() as u8;
        let bracket_color = Color32::from_rgba_unmultiplied(165, 243, 252, bracket_alpha);
        let len = (rect.width().min(rect.height()) * 0.22).clamp(10.0, 22.0);
        let pad = 4.0;
        let r = rect.expand(pad);

        let corners = [
            // Top-left
            (
                Pos2::new(r.left(), r.top() + len),
                Pos2::new(r.left(), r.top()),
                Pos2::new(r.left() + len, r.top()),
            ),
            // Top-right
            (
                Pos2::new(r.right() - len, r.top()),
                Pos2::new(r.right(), r.top()),
                Pos2::new(r.right(), r.top() + len),
            ),
            // Bottom-right
            (
                Pos2::new(r.right(), r.bottom() - len),
                Pos2::new(r.right(), r.bottom()),
                Pos2::new(r.right() - len, r.bottom()),
            ),
            // Bottom-left
            (
                Pos2::new(r.left() + len, r.bottom()),
                Pos2::new(r.left(), r.bottom()),
                Pos2::new(r.left(), r.bottom() - len),
            ),
        ];

        for (a, b, c) in corners {
            painter.line_segment([a, b], Stroke::new(2.2_f32, bracket_color));
            painter.line_segment([b, c], Stroke::new(2.2_f32, bracket_color));
        }
    }

    fn paint_action_pill(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        screen_rect: Rect,
        cutout: Rect,
        pixels_per_point: f32,
        master_alpha: f32,
    ) -> Rect {
        let alpha = (master_alpha * self.pill_alpha).clamp(0.0, 1.0);
        let scale = self.pill_scale.value.max(0.85);
        let slide = self.pill_slide.value;

        let ocr_text = match &self.ocr_state {
            OcrState::Ready(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
            _ => None,
        };

        let pill_height = 42.0 * scale;
        let estimated_width = if ocr_text.is_some() { 510.0 } else { 320.0 } * scale;

        let below_y = cutout.bottom() + 14.0 + slide;
        let above_y = cutout.top() - 14.0 - pill_height - slide;
        let pill_y = if below_y + pill_height + 16.0 <= screen_rect.bottom() {
            below_y
        } else if above_y >= screen_rect.top() + 16.0 {
            above_y
        } else {
            (screen_rect.bottom() - pill_height - 20.0).max(screen_rect.top() + 16.0)
        };

        let pill_x = (cutout.center().x - estimated_width * 0.5)
            .clamp(screen_rect.left() + 16.0, (screen_rect.right() - estimated_width - 16.0).max(16.0));

        let pill_rect = Rect::from_min_size(Pos2::new(pill_x, pill_y), Vec2::new(estimated_width, pill_height));

        let painter = ui.painter();
        let pill_rounding = 999.0;

        // Outer drop shadow
        let shadow_alpha = (110.0 * alpha).round() as u8;
        painter.rect_filled(
            pill_rect.translate(Vec2::new(0.0, 6.0)).expand(2.0),
            pill_rounding,
            Color32::from_rgba_unmultiplied(0, 0, 0, shadow_alpha),
        );

        // Dark Liquid Glass fill: rgba(17, 24, 39, 232)
        let fill_alpha = (232.0 * alpha).round() as u8;
        painter.rect_filled(
            pill_rect,
            pill_rounding,
            Color32::from_rgba_unmultiplied(17, 24, 39, fill_alpha),
        );

        // 1px top specular highlight: rgba(255, 255, 255, 55)
        let spec_alpha = (55.0 * alpha).round() as u8;
        painter.rect_stroke(
            pill_rect,
            pill_rounding,
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, spec_alpha)),
        );

        let mut child_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(pill_rect.shrink2(Vec2::new(14.0, 6.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        child_ui.spacing_mut().item_spacing.x = 8.0;

        // OCR status / preview
        match &self.ocr_state {
            OcrState::Running => {
                child_ui.label(
                    egui::RichText::new("Reading text…")
                        .size(12.0)
                        .color(Color32::from_rgba_unmultiplied(154, 174, 208, (220.0 * alpha) as u8)),
                );
            }
            OcrState::Ready(text) if !text.trim().is_empty() => {
                let preview = truncate_single_line(text, 24);
                child_ui.label(
                    egui::RichText::new(preview)
                        .size(12.0)
                        .color(Color32::from_rgba_unmultiplied(214, 226, 248, (225.0 * alpha) as u8)),
                );

                let copy_label = if self.copied_at.is_some() {
                    "Copied ✓"
                } else {
                    "Copy Text"
                };
                if pill_button(&mut child_ui, copy_label, true, alpha).clicked() {
                    if let Ok(mut cb) = Clipboard::new() {
                        if cb.set_text(text.clone()).is_ok() {
                            self.copied_at = Some(Instant::now());
                        }
                    }
                }
            }
            OcrState::Failed(err) => {
                child_ui.label(
                    egui::RichText::new("OCR unavailable")
                        .size(11.5)
                        .color(Color32::from_rgba_unmultiplied(154, 174, 208, (180.0 * alpha) as u8)),
                )
                .on_hover_text(err);
            }
            _ => {}
        }

        let copy_img_label = if self
            .toast
            .as_ref()
            .map_or(false, |(m, t)| m == "Image Copied ✓" && t.elapsed().as_secs_f32() < 1.2)
        {
            "Image Copied ✓"
        } else {
            "Copy Image"
        };

        if pill_button(&mut child_ui, copy_img_label, false, alpha).clicked() {
            if let Some(screen) = &self.screen {
                let cropped = screen.crop_logical_rect(cutout, pixels_per_point);
                if let Ok(mut cb) = Clipboard::new() {
                    let img = ImageData {
                        width: cropped.width as usize,
                        height: cropped.height as usize,
                        bytes: std::borrow::Cow::Owned(cropped.rgba),
                    };
                    if cb.set_image(img).is_ok() {
                        self.toast = Some(("Image Copied ✓".to_string(), Instant::now()));
                    }
                }
            }
        }

        if pill_button(&mut child_ui, "Search Web", false, alpha).clicked() {
            if let Some(text) = &ocr_text {
                let encoded = urlencoding::encode(text);
                let url = format!("https://www.google.com/search?q={encoded}");
                let _ = open::that(url);
            } else {
                // Copy cropped image to clipboard so user can paste directly into Google Lens
                if let Some(screen) = &self.screen {
                    let cropped = screen.crop_logical_rect(cutout, pixels_per_point);
                    if let Ok(mut cb) = Clipboard::new() {
                        let _ = cb.set_image(ImageData {
                            width: cropped.width as usize,
                            height: cropped.height as usize,
                            bytes: std::borrow::Cow::Owned(cropped.rgba),
                        });
                    }
                }
                let _ = open::that("https://lens.google.com/");
            }
            self.begin_dismiss();
        }

        let _ = ctx;
        pill_rect
    }
}

fn pill_button(ui: &mut Ui, label: &str, accent: bool, alpha: f32) -> egui::Response {
    let a = (255.0 * alpha).round() as u8;
    let fill = if accent {
        Color32::from_rgba_unmultiplied(36, 194, 255, (52.0 * alpha) as u8)
    } else {
        Color32::from_rgba_unmultiplied(30, 41, 59, (190.0 * alpha) as u8)
    };
    let stroke_col = if accent {
        Color32::from_rgba_unmultiplied(56, 189, 248, (140.0 * alpha) as u8)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, (40.0 * alpha) as u8)
    };
    let text_col = Color32::from_rgba_unmultiplied(244, 247, 255, a);

    let btn = egui::Button::new(egui::RichText::new(label).size(11.5).strong().color(text_col))
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, stroke_col))
        .rounding(Rounding::same(999.0));

    ui.add(btn)
}

fn truncate_single_line(s: &str, max_chars: usize) -> String {
    let single: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = single.chars();
    let truncated: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{truncated}…")
    } else {
        truncated
    }
}

/// Renders the Catmull-Rom smoothed freehand lasso with a multi-layered
/// cyan -> indigo -> violet luminous bloom and tapered tail.
fn paint_glowing_lasso(painter: &egui::Painter, raw_points: &[Pos2], alpha: f32) {
    let smooth = smooth_lasso_points(raw_points, 4);
    if smooth.len() < 2 {
        return;
    }

    let total = (smooth.len() - 1) as f32;
    for i in 0..(smooth.len() - 1) {
        let p0 = smooth[i];
        let p1 = smooth[i + 1];
        let t = i as f32 / total;

        // Taper tail smoothly over the first 18% of the stroke
        let taper = (t / 0.18).clamp(0.15, 1.0);

        // Outer soft bloom
        let bloom_col = loop_gradient_color(t, (42.0 * taper * alpha).round() as u8);
        painter.line_segment([p0, p1], Stroke::new(14.0 * taper, bloom_col));

        // Mid glow
        let mid_col = loop_gradient_color(t, (110.0 * taper * alpha).round() as u8);
        painter.line_segment([p0, p1], Stroke::new(7.0 * taper, mid_col));

        // Crisp luminous core
        let core_col = loop_gradient_color(t, (245.0 * taper * alpha).round() as u8);
        painter.line_segment([p0, p1], Stroke::new(2.8 * taper, core_col));
    }
}

/// Paints a UV-mapped screenshot inside a rounded rectangle (`rounding = 16.0`)
/// to punch a full-brightness window through the dimmed backdrop.
fn paint_rounded_textured_rect(
    painter: &egui::Painter,
    texture_id: egui::TextureId,
    rect: Rect,
    screen_rect: Rect,
    rounding: f32,
    alpha: f32,
) {
    let u0 = ((rect.left() - screen_rect.left()) / screen_rect.width()).clamp(0.0, 1.0);
    let v0 = ((rect.top() - screen_rect.top()) / screen_rect.height()).clamp(0.0, 1.0);
    let u1 = ((rect.right() - screen_rect.left()) / screen_rect.width()).clamp(0.0, 1.0);
    let v1 = ((rect.bottom() - screen_rect.top()) / screen_rect.height()).clamp(0.0, 1.0);

    let r = rounding.min(rect.width() * 0.5).min(rect.height() * 0.5);
    let tint = Color32::from_rgba_unmultiplied(255, 255, 255, (255.0 * alpha).round() as u8);

    let mut mesh = Mesh::with_texture(texture_id);
    let center = rect.center();
    let mut ring: Vec<Pos2> = Vec::with_capacity(32);

    let arc_steps = 6;
    let corners = [
        (Pos2::new(rect.right() - r, rect.top() + r), -std::f32::consts::FRAC_PI_2, 0.0),
        (Pos2::new(rect.right() - r, rect.bottom() - r), 0.0, std::f32::consts::FRAC_PI_2),
        (Pos2::new(rect.left() + r, rect.bottom() - r), std::f32::consts::FRAC_PI_2, std::f32::consts::PI),
        (Pos2::new(rect.left() + r, rect.top() + r), std::f32::consts::PI, 3.0 * std::f32::consts::FRAC_PI_2),
    ];

    for (c, start_a, end_a) in corners {
        for s in 0..=arc_steps {
            let a = start_a + (end_a - start_a) * (s as f32 / arc_steps as f32);
            ring.push(Pos2::new(c.x + r * a.cos(), c.y + r * a.sin()));
        }
    }

    let uv_for = |p: Pos2| -> Pos2 {
        let tx = if rect.width() > 0.0 { (p.x - rect.left()) / rect.width() } else { 0.0 };
        let ty = if rect.height() > 0.0 { (p.y - rect.top()) / rect.height() } else { 0.0 };
        Pos2::new(u0 + (u1 - u0) * tx, v0 + (v1 - v0) * ty)
    };

    mesh.vertices.push(Vertex {
        pos: center,
        uv: uv_for(center),
        color: tint,
    });
    for p in &ring {
        mesh.vertices.push(Vertex {
            pos: *p,
            uv: uv_for(*p),
            color: tint,
        });
    }

    let n = ring.len() as u32;
    for i in 0..n {
        let next = (i + 1) % n;
        mesh.add_triangle(0, 1 + i, 1 + next);
    }

    painter.add(egui::Shape::mesh(mesh));
}
