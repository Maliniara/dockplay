//! rustyfiles' look (`look.json`, see its docs/addons.md).

use std::path::PathBuf;
use std::time::SystemTime;

use rf_glass::LookParams;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub dark: bool,
    /// The user turned window materials off (Solid, or the black theme): a plain fill instead of the glass.
    pub solid: bool,
    pub french: bool,
    pub font: String,
    pub text: f32,
    pub glass: LookParams,
    pub fill: [f32; 4],
    pub ink: [f32; 4],
    pub accent: [f32; 4],
}

pub fn path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("RUSTYFILES_LOOK") {
        return Some(p.into());
    }
    let beside = std::env::current_exe().ok().and_then(|e| Some(e.ancestors().nth(3)?.join("look.json")));
    beside.filter(|p| p.exists()).or_else(|| Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"rustyfiles-addons\look.json")))
}

pub fn changed_at() -> Option<SystemTime> {
    std::fs::metadata(path()?).ok()?.modified().ok()
}

pub fn read() -> Look {
    let text = path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    parse(&serde_json::from_str(&text).unwrap_or(Value::Null))
}

fn parse(v: &Value) -> Look {
    let dark = v["theme"].as_str() != Some("light");
    let color = |name: &str, or: [f32; 4]| v["colors"][name].as_str().and_then(hex).unwrap_or(or);
    let glass = |name: &str, or: f32| v["glass"][name].as_f64().map_or(or, |n| n as f32);
    let d = LookParams::DEFAULT;
    let ink = if dark { [1.0, 1.0, 1.0, 0.94] } else { [0.0, 0.0, 0.0, 0.9] };
    Look {
        dark,
        solid: v["theme"].as_str() == Some("black") || v["material"].as_str() == Some("solid"),
        french: v["language"].as_str().is_some_and(|l| l.starts_with("fr")),
        font: v["font"].as_str().unwrap_or("Segoe UI").to_string(),
        text: v["text_percent"].as_f64().unwrap_or(100.0).clamp(50.0, 200.0) as f32 / 100.0,
        glass: LookParams { frost: glass("frost", d.frost), tint: glass("tint", d.tint), refraction: glass("refraction", d.refraction), saturation: glass("saturation", d.saturation) },
        fill: color("card", if dark { [0.17, 0.17, 0.17, 1.0] } else { [0.98, 0.98, 0.98, 1.0] }),
        ink: color("text", ink),
        accent: color("accent", ink),
    }
}

/// `#RRGGBB` or `#RRGGBBAA`.
fn hex(s: &str) -> Option<[f32; 4]> {
    let s = s.strip_prefix('#').filter(|s| s.is_ascii() && (s.len() == 6 || s.len() == 8))?;
    let mut c = [1.0; 4];
    for (i, slot) in c.iter_mut().enumerate().take(s.len() / 2) {
        *slot = f32::from(u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?) / 255.0;
    }
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_is_read_and_a_missing_or_odd_one_still_gives_something_to_draw() {
        let l = parse(&serde_json::json!({"theme":"light","language":"fr-FR","material":"glass","text_percent":125,"glass":{"frost":10},"colors":{"text":"#FF000080"}}));
        assert!(!l.dark && !l.solid && l.french);
        assert_eq!((l.text, l.glass.frost, l.glass.tint), (1.25, 10.0, LookParams::DEFAULT.tint));
        assert_eq!(l.ink, [1.0, 0.0, 0.0, 128.0 / 255.0]);
        let none = parse(&Value::Null);
        assert!(none.dark && !none.solid && none.font == "Segoe UI");
        assert!(parse(&serde_json::json!({"theme":"black"})).solid);
        assert_eq!((hex("#12"), hex("#GG0000"), hex("112233")), (None, None, None));
    }
}
