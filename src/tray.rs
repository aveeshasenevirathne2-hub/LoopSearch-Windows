use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::GlobalHotKeyManager;
use tray_icon::menu::{Menu, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeyPreset {
    pub label: &'static str,
    pub modifiers: Modifiers,
    pub code: Code,
}

pub const HOTKEY_PRESETS: &[HotkeyPreset] = &[
    HotkeyPreset {
        label: "Alt + Space",
        modifiers: Modifiers::ALT,
        code: Code::Space,
    },
    HotkeyPreset {
        label: "Ctrl + Shift + Space",
        modifiers: Modifiers::CONTROL.union(Modifiers::SHIFT),
        code: Code::Space,
    },
    HotkeyPreset {
        label: "Alt + Shift + S",
        modifiers: Modifiers::ALT.union(Modifiers::SHIFT),
        code: Code::KeyS,
    },
    HotkeyPreset {
        label: "Ctrl + Alt + L",
        modifiers: Modifiers::CONTROL.union(Modifiers::ALT),
        code: Code::KeyL,
    },
];

pub struct TrayController {
    _tray: TrayIcon,
    trigger_item: MenuItem,
    pub trigger_id: MenuId,
    pub settings_id: MenuId,
    pub quit_id: MenuId,
    hotkey_manager: GlobalHotKeyManager,
    active_hotkey: Option<HotKey>,
    active_preset_index: usize,
}

impl TrayController {
    pub fn new(preset_index: usize) -> Result<Self, String> {
        let preset_index = preset_index.min(HOTKEY_PRESETS.len().saturating_sub(1));
        let preset = HOTKEY_PRESETS[preset_index];

        let trigger_item = MenuItem::new(format!("Trigger LoopSearch ({})", preset.label), true, None);
        let settings_item = MenuItem::new("Settings", true, None);
        let quit_item = MenuItem::new("Quit", true, None);

        let trigger_id = trigger_item.id().clone();
        let settings_id = settings_item.id().clone();
        let quit_id = quit_item.id().clone();

        let menu = Menu::new();
        menu.append(&trigger_item)
            .map_err(|e| format!("Failed to add tray menu item: {e}"))?;
        menu.append(&settings_item)
            .map_err(|e| format!("Failed to add tray menu item: {e}"))?;
        menu.append(&PredefinedMenuItem::separator())
            .map_err(|e| format!("Failed to add tray separator: {e}"))?;
        menu.append(&quit_item)
            .map_err(|e| format!("Failed to add tray menu item: {e}"))?;

        let icon = build_tray_icon()?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("LoopSearch — Circle to Search")
            .with_icon(icon)
            .build()
            .map_err(|e| format!("Failed to build system tray icon: {e}"))?;

        let hotkey_manager =
            GlobalHotKeyManager::new().map_err(|e| format!("Failed to init global hotkey manager: {e}"))?;

        let hotkey = HotKey::new(Some(preset.modifiers), preset.code);
        let active_hotkey = match hotkey_manager.register(hotkey) {
            Ok(()) => Some(hotkey),
            Err(e) => {
                eprintln!("Warning: could not register initial hotkey {}: {e}", preset.label);
                None
            }
        };

        Ok(Self {
            _tray: tray,
            trigger_item,
            trigger_id,
            settings_id,
            quit_id,
            hotkey_manager,
            active_hotkey,
            active_preset_index: preset_index,
        })
    }

    pub fn active_preset_index(&self) -> usize {
        self.active_preset_index
    }

    pub fn active_hotkey_id(&self) -> Option<u32> {
        self.active_hotkey.map(|hk| hk.id())
    }

    pub fn set_hotkey_preset(&mut self, preset_index: usize) -> Result<(), String> {
        let preset_index = preset_index.min(HOTKEY_PRESETS.len().saturating_sub(1));
        let preset = HOTKEY_PRESETS[preset_index];

        if let Some(prev) = self.active_hotkey.take() {
            let _ = self.hotkey_manager.unregister(prev);
        }

        let next = HotKey::new(Some(preset.modifiers), preset.code);
        self.hotkey_manager
            .register(next)
            .map_err(|e| format!("Could not register {}: {e}", preset.label))?;

        self.active_hotkey = Some(next);
        self.active_preset_index = preset_index;
        self.trigger_item
            .set_text(format!("Trigger LoopSearch ({})", preset.label));
        Ok(())
    }
}

/// Generates a crisp 32x32 vector-rendered RGBA tray icon matching LoopSearch's
/// obsidian + luminous cyan-indigo-violet aesthetic.
fn build_tray_icon() -> Result<Icon, String> {
    let size = 32u32;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    let half = size as f32 * 0.5;
    let outer_r = 14.5f32;
    let ring_r = 8.4f32;
    let ring_thickness = 2.6f32;

    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - half;
            let dy = y as f32 + 0.5 - half;
            let dist = (dx * dx + dy * dy).sqrt();
            let angle = dy.atan2(dx);

            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            let mut a = 0.0f32;

            let bg_alpha = smoothstep(outer_r + 1.0, outer_r - 1.0, dist);
            if bg_alpha > 0.0 {
                r = 6.0;
                g = 10.0;
                b = 22.0;
                a = 242.0 * bg_alpha;

                let rim = smoothstep(1.2, 0.0, (dist - (outer_r - 1.0)).abs());
                let top_bias = ((-dy / outer_r) * 0.5 + 0.5).clamp(0.0, 1.0);
                let rim_alpha = rim * (0.2 + 0.45 * top_bias);
                r = lerp(r, 224.0, rim_alpha);
                g = lerp(g, 240.0, rim_alpha);
                b = lerp(b, 255.0, rim_alpha);
            }

            let ring_dist = (dist - ring_r).abs();
            let ring_core = smoothstep(ring_thickness + 0.7, ring_thickness * 0.35, ring_dist);
            let ring_glow = smoothstep(ring_thickness * 2.6, ring_thickness * 0.4, ring_dist) * 0.5;

            let t = ((angle + std::f32::consts::PI) / (2.0 * std::f32::consts::PI)).clamp(0.0, 1.0);
            let (lr, lg, lb) = if t < 0.5 {
                let u = t * 2.0;
                (lerp(56.0, 129.0, u), lerp(189.0, 140.0, u), lerp(248.0, 248.0, u))
            } else {
                let u = (t - 0.5) * 2.0;
                (lerp(129.0, 192.0, u), lerp(140.0, 132.0, u), lerp(248.0, 252.0, u))
            };

            if ring_glow > 0.0 && bg_alpha > 0.0 {
                r = lerp(r, lr, ring_glow * 0.65);
                g = lerp(g, lg, ring_glow * 0.65);
                b = lerp(b, lb, ring_glow * 0.65);
            }

            if ring_core > 0.0 {
                r = lerp(r, lr, ring_core);
                g = lerp(g, lg, ring_core);
                b = lerp(b, lb, ring_core);
                a = a.max(255.0 * ring_core);
            }

            rgba.push(r.clamp(0.0, 255.0) as u8);
            rgba.push(g.clamp(0.0, 255.0) as u8);
            rgba.push(b.clamp(0.0, 255.0) as u8);
            rgba.push(a.clamp(0.0, 255.0) as u8);
        }
    }

    Icon::from_rgba(rgba, size, size).map_err(|e| format!("Failed to create tray icon: {e}"))
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = edge1 - edge0;
    if denom.abs() < 1e-6 {
        return 0.0;
    }
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
