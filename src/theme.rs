use gpui::{Global, Rgba, rgb};
use std::{collections::BTreeMap, path::PathBuf, process::Command};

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

#[derive(Clone, PartialEq)]
pub struct Theme {
    pub colors: BTreeMap<String, u32>,
    pub palette: Palette,
    pub font: String,
    pub signature: String,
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
        let text = std::fs::read_to_string(state.join("omarchy/current/theme/colors.toml"))
            .or_else(|_| std::fs::read_to_string(config.join("omarchy/current/theme/colors.toml")))
            .unwrap_or_default();
        let signature =
            std::fs::read_to_string(config.join("fontconfig/fonts.conf")).unwrap_or_default();
        let font = if let Some(p) = previous.filter(|p| p.signature == signature) {
            p.font.clone()
        } else {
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
                .unwrap_or_else(|| "monospace".into())
        };
        let colors: BTreeMap<String, u32> = text
            .lines()
            .filter_map(|l| {
                let (k, v) = l.split_once('=')?;
                let v = v.trim().trim_matches('"').strip_prefix('#')?;
                Some((k.trim().to_string(), u32::from_str_radix(v, 16).ok()?))
            })
            .collect();
        let palette = Palette::from_colors(&colors);
        Self {
            colors,
            palette,
            font,
            signature,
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
