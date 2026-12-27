//! Pluto theme & Liquid Glass material engine, ported directly from
//! `gelenmedya/rustyfiles` (`crates/rf-app/src/theme.rs`, `crates/rf-ui/src/tokens.rs`,
//! `crates/rf-ui/src/glass.rs`, and `crates/rf-app/src/glass_preset.rs`).
//!
//! Zero external dependencies so themes parse in microseconds and add virtually no binary size.

use std::fmt::Write as _;

/// Active color scheme matching Rustyfiles `ThemePref`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
pub enum ThemeMode {
    System,
    Light,
    #[default]
    Dark,
    Black,
}

impl ThemeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Black => "black",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "system" => Self::System,
            "light" => Self::Light,
            "black" | "oled" => Self::Black,
            _ => Self::Dark,
        }
    }
}

/// Window backdrop material matching Rustyfiles `BackdropPref` / `Material`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
pub enum GlassMaterial {
    /// Liquid HyperGlass refraction aesthetic (highest translucency + rim specular edge).
    #[default]
    Glass,
    /// Frosted acrylic blur (medium translucency).
    Acrylic,
    /// Subtle Windows 11 Mica tint.
    Mica,
    /// Deeper tabbed-titlebar Mica Alt tint.
    MicaAlt,
    /// Opaque flat surfaces (zero compositor cost, great for low-end TVs or screen recording).
    Solid,
}

impl GlassMaterial {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Glass => "glass",
            Self::Acrylic => "acrylic",
            Self::Mica => "mica",
            Self::MicaAlt => "micaalt",
            Self::Solid => "solid",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "acrylic" => Self::Acrylic,
            "mica" => Self::Mica,
            "micaalt" | "mica_alt" => Self::MicaAlt,
            "solid" => Self::Solid,
            _ => Self::Glass,
        }
    }

    /// Opacity of the window wash on Linux/macOS/Android compositors (matches Rustyfiles `theme.rs`).
    pub fn window_alpha(self) -> f32 {
        match self {
            Self::Glass => 0.45,
            Self::Acrylic => 0.62,
            Self::MicaAlt => 0.74,
            Self::Mica => 0.84,
            Self::Solid => 1.0,
        }
    }

    /// CSS blur radius in logical pixels matching the material's visual density.
    pub fn blur_px(self) -> u32 {
        match self {
            Self::Glass => 28,
            Self::Acrylic => 22,
            Self::MicaAlt => 16,
            Self::Mica => 12,
            Self::Solid => 0,
        }
    }

    /// Color saturation multiplier used by CSS `backdrop-filter`.
    pub fn saturate_percent(self) -> u32 {
        match self {
            Self::Glass => 190,
            Self::Acrylic => 155,
            Self::MicaAlt => 130,
            Self::Mica => 115,
            Self::Solid => 100,
        }
    }
}

/// Glass distribution preset matching Rustyfiles `glass_preset::Preset`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
pub enum GlassPreset {
    /// Glass on window chrome, menus, dock, popups, and cards.
    #[default]
    Everywhere,
    /// Solid/Mica window with frosted glass popups and dock pills only.
    DockOnly,
    /// No glass anywhere (opaque surfaces).
    None,
}

impl GlassPreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Everywhere => "everywhere",
            Self::DockOnly => "dock_only",
            Self::None => "none",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "dock_only" | "dock" => Self::DockOnly,
            "none" => Self::None,
            _ => Self::Everywhere,
        }
    }
}

/// RGBA color stored as 8-bit channels for compact memory footprint.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(hex: u32) -> Self {
        Self {
            r: ((hex >> 16) & 0xFF) as u8,
            g: ((hex >> 8) & 0xFF) as u8,
            b: (hex & 0xFF) as u8,
            a: 255,
        }
    }

    pub fn rgba_hex(hex: u32, alpha: f32) -> Self {
        let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
        Self {
            r: ((hex >> 16) & 0xFF) as u8,
            g: ((hex >> 8) & 0xFF) as u8,
            b: (hex & 0xFF) as u8,
            a,
        }
    }

    pub fn parse_hex(input: &str) -> Option<Self> {
        let s = input.trim().trim_start_matches('#');
        match s.len() {
            6 => {
                let v = u32::from_str_radix(s, 16).ok()?;
                Some(Self::rgb(v))
            }
            8 => {
                let v = u32::from_str_radix(s, 16).ok()?;
                Some(Self {
                    r: ((v >> 24) & 0xFF) as u8,
                    g: ((v >> 16) & 0xFF) as u8,
                    b: ((v >> 8) & 0xFF) as u8,
                    a: (v & 0xFF) as u8,
                })
            }
            _ => None,
        }
    }

    pub fn to_css(self) -> String {
        if self.a == 255 {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            let alpha = (self.a as f32) / 255.0;
            format!("rgba({}, {}, {}, {:.3})", self.r, self.g, self.b, alpha)
        }
    }

    pub fn with_alpha(self, alpha: f32) -> Self {
        Self {
            a: (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
            ..self
        }
    }
}

/// Complete Rustyfiles-compatible palette.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub window_bg: Rgba,
    pub titlebar_bg: Rgba,
    pub sidebar_bg: Rgba,
    pub content_bg: Rgba,
    pub address_bar_bg: Rgba,
    pub card_bg: Rgba,
    pub glass_wash: Rgba,
    pub fallback_panel: Rgba,
    pub bar_bg: Rgba,
    pub tile_bg: Rgba,
    pub tile_hover: Rgba,
    pub border: Rgba,
    pub divider: Rgba,
    pub text: Rgba,
    pub text_secondary: Rgba,
    pub text_tertiary: Rgba,
    pub accent: Rgba,
    pub accent_text: Rgba,
    pub hover: Rgba,
    pub pressed: Rgba,
    pub selection: Rgba,
    pub selection_border: Rgba,
    pub tab_active: Rgba,
    pub danger: Rgba,
    pub success: Rgba,
    pub font_family: String,
    pub text_percent: u16,
}

impl Palette {
    /// Rustyfiles dark Fluent + Liquid Glass palette (default Pluto aesthetic).
    pub fn dark() -> Self {
        let accent = 0x60CDFF;
        Self {
            dark: true,
            window_bg: Rgba::rgba_hex(0x202020, 0.40),
            titlebar_bg: Rgba::rgba_hex(0x1C1C1C, 0.0),
            sidebar_bg: Rgba::rgba_hex(0x000000, 0.0),
            content_bg: Rgba::rgba_hex(0x141414, 0.45),
            address_bar_bg: Rgba::rgba_hex(0x141414, 0.55),
            card_bg: Rgba::rgb(0x2C2C2C),
            // Exact Rustyfiles GLASS_DARK & PANEL_DARK tokens
            glass_wash: Rgba::rgba_hex(0x000000, 0.28),
            fallback_panel: Rgba::rgba_hex(0x1C1C1E, 0.82),
            bar_bg: Rgba::rgba_hex(0x2C2C2C, 0.0),
            tile_bg: Rgba::rgba_hex(0xFFFFFF, 0.0512),
            tile_hover: Rgba::rgba_hex(0xFFFFFF, 0.0837),
            border: Rgba::rgba_hex(0xFFFFFF, 0.08),
            divider: Rgba::rgba_hex(0xFFFFFF, 0.07),
            text: Rgba::rgba_hex(0xFFFFFF, 0.94),
            text_secondary: Rgba::rgba_hex(0xFFFFFF, 0.70),
            text_tertiary: Rgba::rgba_hex(0xFFFFFF, 0.46),
            accent: Rgba::rgb(accent),
            accent_text: Rgba::rgba_hex(0x000000, 0.90),
            hover: Rgba::rgba_hex(0xFFFFFF, 0.06),
            pressed: Rgba::rgba_hex(0xFFFFFF, 0.10),
            selection: Rgba::rgba_hex(0xFFFFFF, 0.085),
            selection_border: Rgba::rgba_hex(accent, 0.55),
            tab_active: Rgba::rgba_hex(0xFFFFFF, 0.06),
            danger: Rgba::rgb(0xFF99A4),
            success: Rgba::rgb(0x6CCB5F),
            font_family: "Segoe UI Variable, SF Pro Text, Inter, system-ui, sans-serif".to_string(),
            text_percent: 100,
        }
    }

    /// Rustyfiles light Fluent + Liquid Glass palette.
    pub fn light() -> Self {
        let accent = 0x005FB8;
        Self {
            dark: false,
            window_bg: Rgba::rgba_hex(0xF3F3F3, 0.30),
            titlebar_bg: Rgba::rgba_hex(0xEBEBEB, 0.0),
            sidebar_bg: Rgba::rgba_hex(0xFFFFFF, 0.0),
            content_bg: Rgba::rgba_hex(0xFFFFFF, 0.50),
            address_bar_bg: Rgba::rgba_hex(0xFFFFFF, 0.72),
            card_bg: Rgba::rgb(0xF9F9F9),
            // Exact Rustyfiles GLASS_LIGHT & PANEL_LIGHT tokens
            glass_wash: Rgba::rgba_hex(0xFFFFFF, 0.45),
            fallback_panel: Rgba::rgba_hex(0xF5F5F7, 0.86),
            bar_bg: Rgba::rgba_hex(0xF9F9F9, 0.0),
            tile_bg: Rgba::rgba_hex(0xFFFFFF, 0.70),
            tile_hover: Rgba::rgba_hex(0xF9F9F9, 0.50),
            border: Rgba::rgba_hex(0x000000, 0.07),
            divider: Rgba::rgba_hex(0x000000, 0.07),
            text: Rgba::rgba_hex(0x000000, 0.90),
            text_secondary: Rgba::rgba_hex(0x000000, 0.62),
            text_tertiary: Rgba::rgba_hex(0x000000, 0.45),
            accent: Rgba::rgb(accent),
            accent_text: Rgba::rgb(0xFFFFFF),
            hover: Rgba::rgba_hex(0x000000, 0.04),
            pressed: Rgba::rgba_hex(0x000000, 0.07),
            selection: Rgba::rgba_hex(0x000000, 0.06),
            selection_border: Rgba::rgba_hex(accent, 0.55),
            tab_active: Rgba::rgba_hex(0xFFFFFF, 0.70),
            danger: Rgba::rgb(0xC42B1C),
            success: Rgba::rgb(0x0F7B0F),
            font_family: "Segoe UI Variable, SF Pro Text, Inter, system-ui, sans-serif".to_string(),
            text_percent: 100,
        }
    }

    /// Rustyfiles pure-black OLED palette (zero glow waste on OLED phones & TVs).
    pub fn black() -> Self {
        let mut p = Self::dark();
        p.window_bg = Rgba::rgb(0x000000);
        p.content_bg = Rgba::rgb(0x000000);
        p.address_bar_bg = Rgba::rgb(0x0A0A0A);
        p.card_bg = Rgba::rgb(0x0A0A0A);
        p.glass_wash = Rgba::rgba_hex(0x000000, 0.92);
        p.fallback_panel = Rgba::rgb(0x0A0A0A);
        p.tile_bg = Rgba::rgba_hex(0xFFFFFF, 0.04);
        p.tile_hover = Rgba::rgba_hex(0xFFFFFF, 0.08);
        p.border = Rgba::rgba_hex(0xFFFFFF, 0.14);
        p.divider = Rgba::rgba_hex(0xFFFFFF, 0.12);
        p.text = Rgba::rgb(0xFFFFFF);
        p.text_secondary = Rgba::rgba_hex(0xFFFFFF, 0.72);
        p.text_tertiary = Rgba::rgba_hex(0xFFFFFF, 0.50);
        p.hover = Rgba::rgba_hex(0xFFFFFF, 0.08);
        p.pressed = Rgba::rgba_hex(0xFFFFFF, 0.12);
        p.selection = Rgba::rgba_hex(0xFFFFFF, 0.11);
        p.tab_active = Rgba::rgba_hex(0xFFFFFF, 0.08);
        p
    }

    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self::light(),
            ThemeMode::Black => Self::black(),
            ThemeMode::Dark | ThemeMode::System => Self::dark(),
        }
    }

    /// Apply material wash strength & return effective palette (matching Rustyfiles `for_window`).
    pub fn with_material(mut self, material: GlassMaterial, surface_opacity: f32) -> Self {
        if self.window_bg == Rgba::rgb(0x000000) && self.content_bg == Rgba::rgb(0x000000) {
            return self; // OLED Black stays pure black
        }
        let op = surface_opacity.clamp(0.05, 0.95);
        match material {
            GlassMaterial::Solid => {
                self.window_bg = self.window_bg.with_alpha(1.0);
                self.content_bg = self.content_bg.with_alpha(1.0);
                self.glass_wash = self.card_bg.with_alpha(1.0);
            }
            GlassMaterial::Glass => {
                self.window_bg = self.window_bg.with_alpha((0.45 * op / 0.5).clamp(0.18, 0.85));
                self.content_bg = self.content_bg.with_alpha((0.36 * op / 0.5).clamp(0.14, 0.80));
            }
            other => {
                let a = other.window_alpha();
                self.window_bg = self.window_bg.with_alpha(a);
                self.content_bg = self.content_bg.with_alpha((a + 0.08).min(0.95));
            }
        }
        self
    }

    /// Apply overrides from a Rustyfiles-compatible `theme.toml` string.
    /// Supports top-level `font`, `text_percent`, and `[dark]` / `[light]` tables.
    pub fn apply_theme_toml(&mut self, toml_src: &str) {
        let mut section = "";
        let want = if self.dark { "dark" } else { "light" };
        for raw_line in toml_src.lines() {
            let line = strip_toml_comment(raw_line).trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                section = line[1..line.len() - 1].trim();
                continue;
            }
            let Some((k, v_raw)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim();
            let val = v_raw.trim().trim_matches('"').trim_matches('\'');
            if section.is_empty() {
                match key {
                    "font" if !val.is_empty() => self.font_family = val.to_string(),
                    "text_percent" => {
                        if let Ok(pct) = val.parse::<u16>() {
                            self.text_percent = pct.clamp(75, 125);
                        }
                    }
                    _ => {}
                }
                continue;
            }
            if section != want {
                continue;
            }
            let Some(color) = Rgba::parse_hex(val) else {
                continue;
            };
            match key {
                "window_bg" => self.window_bg = color,
                "titlebar_bg" => self.titlebar_bg = color,
                "sidebar_bg" => self.sidebar_bg = color,
                "content_bg" => self.content_bg = color,
                "address_bar_bg" => self.address_bar_bg = color,
                "card_bg" => self.card_bg = color,
                "bar_bg" => self.bar_bg = color,
                "tile_bg" => self.tile_bg = color,
                "tile_hover" => self.tile_hover = color,
                "border" => self.border = color,
                "divider" => self.divider = color,
                "text" => self.text = color,
                "text_secondary" => self.text_secondary = color,
                "text_tertiary" => self.text_tertiary = color,
                "accent" => self.accent = color,
                "accent_text" => self.accent_text = color,
                "hover" => self.hover = color,
                "pressed" => self.pressed = color,
                "selection" => self.selection = color,
                "selection_border" => self.selection_border = color,
                "tab_active" => self.tab_active = color,
                "danger" => self.danger = color,
                _ => {}
            }
        }
    }

    /// Emit CSS custom properties for the embedded UI shell & native WebView surfaces.
    pub fn to_css_vars(&self, material: GlassMaterial) -> String {
        let mut s = String::with_capacity(1024);
        let _ = writeln!(s, "--pluto-window-bg: {};", self.window_bg.to_css());
        let _ = writeln!(s, "--pluto-titlebar-bg: {};", self.titlebar_bg.to_css());
        let _ = writeln!(s, "--pluto-sidebar-bg: {};", self.sidebar_bg.to_css());
        let _ = writeln!(s, "--pluto-content-bg: {};", self.content_bg.to_css());
        let _ = writeln!(s, "--pluto-address-bg: {};", self.address_bar_bg.to_css());
        let _ = writeln!(s, "--pluto-card-bg: {};", self.card_bg.to_css());
        let _ = writeln!(s, "--pluto-glass-wash: {};", self.glass_wash.to_css());
        let _ = writeln!(s, "--pluto-fallback-panel: {};", self.fallback_panel.to_css());
        let _ = writeln!(s, "--pluto-tile-bg: {};", self.tile_bg.to_css());
        let _ = writeln!(s, "--pluto-tile-hover: {};", self.tile_hover.to_css());
        let _ = writeln!(s, "--pluto-border: {};", self.border.to_css());
        let _ = writeln!(s, "--pluto-divider: {};", self.divider.to_css());
        let _ = writeln!(s, "--pluto-text: {};", self.text.to_css());
        let _ = writeln!(s, "--pluto-text-2: {};", self.text_secondary.to_css());
        let _ = writeln!(s, "--pluto-text-3: {};", self.text_tertiary.to_css());
        let _ = writeln!(s, "--pluto-accent: {};", self.accent.to_css());
        let _ = writeln!(s, "--pluto-accent-text: {};", self.accent_text.to_css());
        let _ = writeln!(s, "--pluto-hover: {};", self.hover.to_css());
        let _ = writeln!(s, "--pluto-pressed: {};", self.pressed.to_css());
        let _ = writeln!(s, "--pluto-selection: {};", self.selection.to_css());
        let _ = writeln!(s, "--pluto-selection-border: {};", self.selection_border.to_css());
        let _ = writeln!(s, "--pluto-tab-active: {};", self.tab_active.to_css());
        let _ = writeln!(s, "--pluto-danger: {};", self.danger.to_css());
        let _ = writeln!(s, "--pluto-success: {};", self.success.to_css());
        let _ = writeln!(s, "--pluto-blur: {}px;", material.blur_px());
        let _ = writeln!(s, "--pluto-saturate: {}%;", material.saturate_percent());
        let _ = writeln!(s, "--pluto-font: {};", self.font_family);
        let _ = writeln!(s, "--pluto-text-scale: {:.3};", self.text_percent as f32 / 100.0);
        // Rustyfiles Liquid Glass capsule switch geometry constants (46x20 logical px).
        let _ = writeln!(s, "--pluto-switch-w: 46px;");
        let _ = writeln!(s, "--pluto-switch-h: 20px;");
        s
    }

    /// Compact JSON payload for IPC, Android Jetpack Compose, and settings sync.
    pub fn to_json(&self, material: GlassMaterial, preset: GlassPreset) -> String {
        format!(
            concat!(
                "{{\"dark\":{},\"material\":\"{}\",\"preset\":\"{}\",",
                "\"windowBg\":\"{}\",\"contentBg\":\"{}\",\"glassWash\":\"{}\",",
                "\"fallbackPanel\":\"{}\",\"tileBg\":\"{}\",\"tileHover\":\"{}\",",
                "\"border\":\"{}\",\"text\":\"{}\",\"textSecondary\":\"{}\",",
                "\"accent\":\"{}\",\"accentText\":\"{}\",\"danger\":\"{}\",",
                "\"blurPx\":{},\"saturatePercent\":{},\"textPercent\":{}}}"
            ),
            self.dark,
            material.as_str(),
            preset.as_str(),
            self.window_bg.to_css(),
            self.content_bg.to_css(),
            self.glass_wash.to_css(),
            self.fallback_panel.to_css(),
            self.tile_bg.to_css(),
            self.tile_hover.to_css(),
            self.border.to_css(),
            self.text.to_css(),
            self.text_secondary.to_css(),
            self.accent.to_css(),
            self.accent_text.to_css(),
            self.danger.to_css(),
            material.blur_px(),
            material.saturate_percent(),
            self.text_percent
        )
    }
}

/// Complete theme preferences for Pluto.
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeConfig {
    pub mode: ThemeMode,
    pub material: GlassMaterial,
    pub preset: GlassPreset,
    pub surface_opacity: f32,
    pub accent_override: Option<String>,
    pub custom_theme_toml: Option<String>,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            mode: ThemeMode::Dark,
            material: GlassMaterial::Glass,
            preset: GlassPreset::Everywhere,
            surface_opacity: 0.50,
            accent_override: None,
            custom_theme_toml: None,
        }
    }
}

impl ThemeConfig {
    pub fn resolve(&self) -> Palette {
        let mut p = Palette::for_mode(self.mode).with_material(self.material, self.surface_opacity);
        if let Some(ref toml_src) = self.custom_theme_toml {
            p.apply_theme_toml(toml_src);
        }
        if let Some(ref accent) = self.accent_override
            && let Some(rgba) = Rgba::parse_hex(accent)
        {
            p.accent = rgba;
            p.selection_border = rgba.with_alpha(0.55);
        }
        p
    }
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    for (idx, ch) in line.char_indices() {
        match ch {
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_double && !in_single => return &line[..idx],
            _ => {}
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rustyfiles_tokens_match_upstream() {
        let dark = Palette::dark();
        assert_eq!(dark.accent, Rgba::rgb(0x60CDFF));
        assert_eq!(dark.glass_wash, Rgba::rgba_hex(0x000000, 0.28));
        assert_eq!(dark.fallback_panel, Rgba::rgba_hex(0x1C1C1E, 0.82));

        let light = Palette::light();
        assert_eq!(light.accent, Rgba::rgb(0x005FB8));
        assert_eq!(light.glass_wash, Rgba::rgba_hex(0xFFFFFF, 0.45));
        assert_eq!(light.fallback_panel, Rgba::rgba_hex(0xF5F5F7, 0.86));
    }

    #[test]
    fn parses_rustyfiles_theme_toml_folder() {
        let sample = r##"
            font = "Jade Sans"
            text_percent = 112

            [dark]
            accent = "#88C0D0"
            content_bg = "#3B4252CC"

            [light]
            accent = "#5E81AC"
        "##;
        let mut dark = Palette::dark();
        dark.apply_theme_toml(sample);
        assert_eq!(dark.font_family, "Jade Sans");
        assert_eq!(dark.text_percent, 112);
        assert_eq!(dark.accent, Rgba::rgb(0x88C0D0));
        assert_eq!(dark.content_bg, Rgba::new(0x3B, 0x42, 0x52, 0xCC));

        let mut light = Palette::light();
        light.apply_theme_toml(sample);
        assert_eq!(light.accent, Rgba::rgb(0x5E81AC));
    }

    #[test]
    fn material_solid_is_opaque_and_zero_blur() {
        let p = Palette::dark().with_material(GlassMaterial::Solid, 0.35);
        assert_eq!(p.window_bg.a, 255);
        assert_eq!(GlassMaterial::Solid.blur_px(), 0);
        assert!(GlassMaterial::Glass.blur_px() > GlassMaterial::Mica.blur_px());
    }
}
