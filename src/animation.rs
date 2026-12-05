use egui::{Color32, Pos2, Rect, Vec2};

/// 1D damped harmonic oscillator for 60/120fps Apple-grade spring physics.
#[derive(Debug, Clone, Copy)]
pub struct Spring1D {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    pub stiffness: f32,
    pub damping: f32,
}

impl Spring1D {
    pub fn new(initial: f32, stiffness: f32, damping: f32) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target: initial,
            stiffness,
            damping,
        }
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    /// Sub-stepped semi-implicit Euler integration so high-stiffness springs stay
    /// unconditionally stable across 60Hz, 120Hz, and 240Hz displays.
    pub fn step(&mut self, dt: f32) -> bool {
        let dt = dt.clamp(0.0, 0.05);
        if dt <= 0.0 {
            return !self.is_settled();
        }

        let substeps = 4;
        let sub_dt = dt / substeps as f32;
        for _ in 0..substeps {
            let displacement = self.value - self.target;
            let accel = -self.stiffness * displacement - self.damping * self.velocity;
            self.velocity += accel * sub_dt;
            self.value += self.velocity * sub_dt;
        }

        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }

    pub fn is_settled(&self) -> bool {
        (self.value - self.target).abs() < 0.002 && self.velocity.abs() < 0.01
    }
}

/// 4-channel spring for smooth morphing of a selection rectangle.
#[derive(Debug, Clone, Copy)]
pub struct SpringRect {
    pub left: Spring1D,
    pub top: Spring1D,
    pub right: Spring1D,
    pub bottom: Spring1D,
}

impl SpringRect {
    pub fn new(initial: Rect, stiffness: f32, damping: f32) -> Self {
        Self {
            left: Spring1D::new(initial.left(), stiffness, damping),
            top: Spring1D::new(initial.top(), stiffness, damping),
            right: Spring1D::new(initial.right(), stiffness, damping),
            bottom: Spring1D::new(initial.bottom(), stiffness, damping),
        }
    }

    pub fn set_target(&mut self, target: Rect) {
        self.left.target = target.left();
        self.top.target = target.top();
        self.right.target = target.right();
        self.bottom.target = target.bottom();
    }

    pub fn snap(&mut self, rect: Rect) {
        self.left.snap(rect.left());
        self.top.snap(rect.top());
        self.right.snap(rect.right());
        self.bottom.snap(rect.bottom());
    }

    pub fn step(&mut self, dt: f32) -> bool {
        let a = self.left.step(dt);
        let b = self.top.step(dt);
        let c = self.right.step(dt);
        let d = self.bottom.step(dt);
        a || b || c || d
    }

    pub fn rect(&self) -> Rect {
        Rect::from_min_max(
            Pos2::new(self.left.value.min(self.right.value), self.top.value.min(self.bottom.value)),
            Pos2::new(self.left.value.max(self.right.value), self.top.value.max(self.bottom.value)),
        )
    }
}

#[inline]
pub fn cubic_ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

#[inline]
pub fn cubic_ease_in(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t
}

#[inline]
pub fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

#[inline]
pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(
        lerp_f32(a.r() as f32, b.r() as f32, t).round() as u8,
        lerp_f32(a.g() as f32, b.g() as f32, t).round() as u8,
        lerp_f32(a.b() as f32, b.b() as f32, t).round() as u8,
        lerp_f32(a.a() as f32, b.a() as f32, t).round() as u8,
    )
}

/// Apple Intelligence / Circle-to-Search gradient:
/// `#38BDF8` (cyan) -> `#818CF8` (indigo) -> `#C084FC` (violet).
pub fn loop_gradient_color(t: f32, alpha: u8) -> Color32 {
    let cyan = Color32::from_rgba_unmultiplied(56, 189, 248, alpha);
    let indigo = Color32::from_rgba_unmultiplied(129, 140, 248, alpha);
    let violet = Color32::from_rgba_unmultiplied(192, 132, 252, alpha);

    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        lerp_color(cyan, indigo, t * 2.0)
    } else {
        lerp_color(indigo, violet, (t - 0.5) * 2.0)
    }
}

/// Smooths raw cursor drag points with a Catmull-Rom spline so the glowing lasso
/// has zero jagged corners.
pub fn smooth_lasso_points(raw: &[Pos2], subdivisions_per_segment: usize) -> Vec<Pos2> {
    if raw.len() < 3 || subdivisions_per_segment == 0 {
        return raw.to_vec();
    }

    let mut out = Vec::with_capacity(raw.len() * subdivisions_per_segment + 1);
    out.push(raw[0]);

    for i in 0..(raw.len() - 1) {
        let p0 = if i == 0 { raw[0] } else { raw[i - 1] };
        let p1 = raw[i];
        let p2 = raw[i + 1];
        let p3 = if i + 2 < raw.len() { raw[i + 2] } else { raw[raw.len() - 1] };

        for step in 1..=subdivisions_per_segment {
            let t = step as f32 / subdivisions_per_segment as f32;
            out.push(catmull_rom(p0, p1, p2, p3, t));
        }
    }

    out
}

#[inline]
fn catmull_rom(p0: Pos2, p1: Pos2, p2: Pos2, p3: Pos2, t: f32) -> Pos2 {
    let t2 = t * t;
    let t3 = t2 * t;

    let x = 0.5
        * ((2.0 * p1.x)
            + (-p0.x + p2.x) * t
            + (2.0 * p0.x - 5.0 * p1.x + 4.0 * p2.x - p3.x) * t2
            + (-p0.x + 3.0 * p1.x - 3.0 * p2.x + p3.x) * t3);

    let y = 0.5
        * ((2.0 * p1.y)
            + (-p0.y + p2.y) * t
            + (2.0 * p0.y - 5.0 * p1.y + 4.0 * p2.y - p3.y) * t2
            + (-p0.y + 3.0 * p1.y - 3.0 * p2.y + p3.y) * t3);

    Pos2::new(x, y)
}

/// Computes the tight bounding box of the lasso stroke, clamped to `screen_bounds`,
/// ensuring a minimum width and height of `min_size` logical pixels.
pub fn compute_selection_rect(points: &[Pos2], screen_bounds: Rect, min_size: f32) -> Rect {
    if points.is_empty() {
        let center = screen_bounds.center();
        return Rect::from_center_size(center, Vec2::splat(min_size));
    }

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for p in points {
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_x = max_x.max(p.x);
        max_y = max_y.max(p.y);
    }

    let mut width = (max_x - min_x).max(min_size);
    let mut height = (max_y - min_y).max(min_size);

    width = width.min(screen_bounds.width());
    height = height.min(screen_bounds.height());

    let mut left = min_x;
    let mut top = min_y;

    if left < screen_bounds.left() {
        left = screen_bounds.left();
    }
    if top < screen_bounds.top() {
        top = screen_bounds.top();
    }
    if left + width > screen_bounds.right() {
        left = (screen_bounds.right() - width).max(screen_bounds.left());
    }
    if top + height > screen_bounds.bottom() {
        top = (screen_bounds.bottom() - height).max(screen_bounds.top());
    }

    Rect::from_min_size(Pos2::new(left, top), Vec2::new(width, height))
}
