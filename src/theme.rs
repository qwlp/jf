use gpui::{Global, Rgba, rgb};
use std::{collections::BTreeMap, path::PathBuf, process::Command};
#[derive(Clone, PartialEq)]
pub struct Theme {
    pub colors: BTreeMap<String, u32>,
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
        let colors = text
            .lines()
            .filter_map(|l| {
                let (k, v) = l.split_once('=')?;
                let v = v.trim().trim_matches('"').strip_prefix('#')?;
                Some((k.trim().to_string(), u32::from_str_radix(v, 16).ok()?))
            })
            .collect();
        Self {
            colors,
            font,
            signature,
        }
    }
    pub fn color(&self, role: &str) -> Rgba {
        rgb(self.colors.get(role).copied().unwrap_or(match role {
            "foreground" => 0xe4e4ef,
            "accent" => 0xc9ab25,
            "red" => 0xc73c3f,
            "orange" => 0xcc8c3c,
            "green" => 0x73c936,
            "blue" => 0x96a6c8,
            "magenta" => 0x9e95c7,
            "muted" => 0x565f73,
            "selection" => 0x484848,
            "lighter_background" => 0x282828,
            "dark_background" => 0x101010,
            _ => 0x181818,
        }))
    }
}
