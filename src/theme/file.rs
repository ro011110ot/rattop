//! Theme files of btop: `theme[cpu_box]="#3d7b46"`.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use super::{Gradient, Gradients, Rgb, Stop, mix, parse_color};
use crate::config::{DEFAULT_THEME, base_directory};

/// The colors of a theme by name. Missing ones use the default theme.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Palette(HashMap<String, Rgb>);

impl Palette {
    pub fn parse(text: &str) -> Self {
        let color = |line: &str| {
            let (name, value) = line.trim().strip_prefix("theme[")?.split_once("]=")?;
            // A value can be followed by a comment.
            let value = match value.strip_prefix(['"', '\'']) {
                Some(rest) => rest.split(['"', '\'']).next()?,
                None => value.split_whitespace().next()?,
            };
            Some((name.to_owned(), theme_color(value)?))
        };
        Self(text.lines().filter_map(color).collect())
    }

    pub fn get(&self, name: &str) -> Option<Rgb> {
        self.0.get(name).copied()
    }

    /// btop has three colors for 0, 50 and 100 %. They are placed on our stops, so that
    /// the last color starts at 90 % like the red of the default theme.
    fn gradient(&self, name: &str) -> Option<Gradient> {
        let part = |part: &str| self.get(&format!("{name}_{part}"));
        let start = part("start")?;
        let end = part("end").unwrap_or(start);
        let middle = part("mid").unwrap_or_else(|| mix(start, end, 0.5));
        let stop = |percent, color| Stop { percent, color };
        Gradient::new(vec![
            stop(0.0, start),
            stop(50.0, middle),
            stop(75.0, mix(middle, end, 0.5)),
            stop(90.0, end),
        ])
    }

    pub fn gradients(&self) -> Gradients {
        let gradient = |name: &str| self.gradient(name).unwrap_or_default();
        Gradients {
            cpu: gradient("cpu"),
            memory: gradient("used"),
            swap: gradient("used"),
            gpu: gradient("cpu"),
            temperature: gradient("temp"),
            disk: gradient("used"),
            network: gradient("download"),
            pressure: gradient("cpu"),
        }
    }
}

/// `#RRGGBB`, `#GG` for grey, or `R G B` in decimal.
fn theme_color(text: &str) -> Option<Rgb> {
    if let Some(grey) = text.strip_prefix('#').filter(|hex| hex.len() == 2) {
        let grey = u8::from_str_radix(grey, 16).ok()?;
        return Some((grey, grey, grey));
    }
    if text.starts_with('#') {
        return parse_color(text);
    }
    let mut parts = text.split_whitespace().map(|part| part.parse().ok());
    Some((parts.next()??, parts.next()??, parts.next()??))
}

fn directories() -> Vec<PathBuf> {
    let config = base_directory("XDG_CONFIG_HOME", ".config");
    let own = config
        .iter()
        .flat_map(|config| [config.join("rattop/themes"), config.join("btop/themes")]);
    let system = ["/usr/local/share/btop/themes", "/usr/share/btop/themes"];
    own.chain(system.map(PathBuf::from)).collect()
}

/// Names of all themes that can be found, the default first.
pub fn names() -> Vec<String> {
    let mut found = BTreeSet::new();
    for directory in directories() {
        for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
            let path = entry.path();
            if path
                .extension()
                .is_some_and(|extension| extension == "theme")
                && let Some(name) = path.file_stem().and_then(|name| name.to_str())
            {
                found.insert(name.to_owned());
            }
        }
    }
    found.remove(DEFAULT_THEME);
    let mut names = vec![DEFAULT_THEME.to_owned()];
    names.extend(found);
    names
}

/// `theme` is a name or the path of a file.
pub fn load(theme: &str) -> Result<Palette> {
    if theme == DEFAULT_THEME {
        return Ok(Palette::default());
    }
    let path = if theme.contains('/') {
        PathBuf::from(theme)
    } else {
        let file = format!("{}.theme", theme.trim_end_matches(".theme"));
        let mut candidates = directories().into_iter().map(|path| path.join(&file));
        candidates
            .find(|path| path.is_file())
            .with_context(|| format!("there is no theme \"{theme}\", see --list-themes"))?
    };
    read(&path)
}

fn read(path: &Path) -> Result<Palette> {
    let text = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let palette = Palette::parse(&String::from_utf8_lossy(&text));
    if palette.0.is_empty() {
        bail!("{} contains no colors", path.display());
    }
    Ok(palette)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Depth;

    #[test]
    fn all_notations() {
        let palette = Palette::parse(
            "# comment\ntheme[main_bg]=\"\"\ntheme[main_fg]=\"#cc\"\n\
             theme[title]='#102030' # note\ntheme[hi_fg]=\"1 2 3\"\n\
             theme[div_line]=#0a0b0c\ntheme[bad]=\"#12345\"\nnonsense\n",
        );
        assert_eq!(
            palette.get("main_bg"),
            None,
            "empty means the terminal's own"
        );
        assert_eq!(palette.get("main_fg"), Some((0xcc, 0xcc, 0xcc)));
        assert_eq!(palette.get("title"), Some((0x10, 0x20, 0x30)));
        assert_eq!(palette.get("hi_fg"), Some((1, 2, 3)));
        assert_eq!(palette.get("div_line"), Some((10, 11, 12)));
        assert_eq!(palette.get("bad"), None);
    }

    #[test]
    fn gradients_with_missing_parts() {
        let palette = Palette::parse(
            "theme[cpu_start]=\"0 0 0\"\ntheme[cpu_mid]=\"\"\ntheme[cpu_end]=\"200 0 0\"\n\
             theme[temp_start]=\"5 5 5\"\n",
        );
        let gradients = palette.gradients();
        let red = |gradient: &Gradient, percent| match gradient.color(percent, Depth::TrueColor) {
            ratatui::style::Color::Rgb(red, ..) => red,
            other => panic!("{other:?}"),
        };
        assert_eq!(red(&gradients.cpu, 50.0), 100);
        assert_eq!(red(&gradients.cpu, 95.0), 200);
        assert_eq!(red(&gradients.temperature, 80.0), 5);
        assert_eq!(gradients.disk, Gradient::default());
    }

    #[test]
    fn unknown_theme_is_an_error() {
        let error = load("does-not-exist").unwrap_err().to_string();
        assert!(error.contains("--list-themes"));
        assert!(load("/nonexistent/x.theme").is_err());
        assert_eq!(load("default").unwrap(), Palette::default());
    }
}
