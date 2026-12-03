use gpui::{Global, Rgba, SharedString, rgb};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::SystemTime,
};

#[derive(Clone, Copy, PartialEq)]
pub struct Palette {
    pub foreground: Rgba,
    pub accent: Rgba,
    pub red: Rgba,
    pub orange: Rgba,
    pub green: Rgba,
    pub blue: Rgba,
    pub magenta: Rgba,
    pub muted: Rgba,
    pub selection: Rgba,
    pub lighter_background: Rgba,
    pub dark_background: Rgba,
    pub background: Rgba,
    pub border: Rgba,
    pub subtle_border: Rgba,
}

fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

impl Palette {
    fn from_colors(colors: &BTreeMap<String, u32>) -> Self {
        let get = |role: &str, default: u32| rgb(colors.get(role).copied().unwrap_or(default));
        let background = get("background", 0x181818);
        let selection = get("selection", 0x484848);
        let lighter_background = get("lighter_background", 0x282828);
        Self {
            foreground: get("foreground", 0xe4e4ef),
            accent: get("accent", 0xc9ab25),
            red: get("red", 0xc73c3f),
            orange: get("orange", 0xcc8c3c),
            green: get("green", 0x73c936),
            blue: get("blue", 0x96a6c8),
            magenta: get("magenta", 0x9e95c7),
            muted: get("muted", 0x565f73),
            selection,
            lighter_background,
            dark_background: get("dark_background", 0x101010),
            background,
            border: mix(background, selection, 0.55),
            subtle_border: mix(background, lighter_background, 0.70),
        }
    }
}

fn file_stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[derive(Clone, PartialEq)]
pub struct Theme {
    pub colors: Arc<BTreeMap<String, u32>>,
    pub palette: Palette,
    pub font: SharedString,
    pub signature: u64,
    colors_stamp: Option<(SystemTime, u64)>,
    fonts_stamp: Option<(SystemTime, u64)>,
}

impl Global for Theme {}

impl Theme {
    pub fn load(previous: Option<&Self>) -> Self {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        let state = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/state"));
        let state_colors = state.join("omarchy/current/theme/colors.toml");
        let config_colors = config.join("omarchy/current/theme/colors.toml");
        let colors_path = if state_colors.exists() {
            state_colors
        } else {
            config_colors
        };
        let fonts_path = config.join("fontconfig/fonts.conf");
        let colors_stamp = file_stamp(&colors_path);
        let fonts_stamp = file_stamp(&fonts_path);

        if let Some(prev) = previous {
            if prev.colors_stamp == colors_stamp && prev.fonts_stamp == fonts_stamp {
                return prev.clone();
            }
        }

        let (signature, font) = if let Some(prev) = previous.filter(|p| p.fonts_stamp == fonts_stamp) {
            (prev.signature, prev.font.clone())
        } else {
            let sig_text = std::fs::read_to_string(&fonts_path).unwrap_or_default();
            let signature = fnv1a(sig_text.as_bytes());
            let font = if let Some(p) = previous.filter(|p| p.signature == signature) {
                p.font.clone()
            } else {
                SharedString::from(
                    Command::new("fc-match")
                        .args(["monospace", "-f", "%{family}"])
                        .output()
                        .ok()
                        .filter(|o| o.status.success())
                        .map(|o| {
                            String::from_utf8_lossy(&o.stdout)
                                .split(',')
                                .next()
                                .unwrap_or("monospace")
                                .trim()
                                .to_string()
                        })
                        .filter(|f| !f.is_empty())
                        .unwrap_or_else(|| "monospace".into()),
                )
            };
            (signature, font)
        };

        let (colors, palette) =
            if let Some(prev) = previous.filter(|p| p.colors_stamp == colors_stamp) {
                (prev.colors.clone(), prev.palette)
            } else {
                let text = std::fs::read_to_string(&colors_path).unwrap_or_default();
                let colors: BTreeMap<String, u32> = text
                    .lines()
                    .filter_map(|l| {
                        let (k, v) = l.split_once('=')?;
                        let v = v.trim().trim_matches('"').strip_prefix('#')?;
                        Some((k.trim().to_string(), u32::from_str_radix(v, 16).ok()?))
                    })
                    .collect();
                let palette = Palette::from_colors(&colors);
                (Arc::new(colors), palette)
            };

        Self {
            colors,
            palette,
            font,
            signature,
            colors_stamp,
            fonts_stamp,
        }
    }

    #[inline]
    pub fn color(&self, role: &str) -> Rgba {
        match role {
            "foreground" => self.palette.foreground,
            "accent" => self.palette.accent,
            "red" => self.palette.red,
            "orange" => self.palette.orange,
            "green" => self.palette.green,
            "blue" => self.palette.blue,
            "magenta" => self.palette.magenta,
            "muted" => self.palette.muted,
            "selection" => self.palette.selection,
            "lighter_background" => self.palette.lighter_background,
            "dark_background" => self.palette.dark_background,
            "background" => self.palette.background,
            "border" => self.palette.border,
            "subtle_border" => self.palette.subtle_border,
            other => self
                .colors
                .get(other)
                .copied()
                .map(rgb)
                .unwrap_or(self.palette.background),
        }
    }
}
