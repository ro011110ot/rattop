use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, Result};
use toml_edit::{DocumentMut, Value};

use super::{Config, Settings, TEMPLATE};

/// Writes the given settings and leaves everything else in the file as it is, comments
/// included. A new file starts as the template.
pub fn save(path: &Path, settings: &Settings, keys: &[&str]) -> Result<()> {
    // A link, as used for dotfiles, must stay one.
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let old = match fs::read_to_string(&target) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => TEMPLATE.to_owned(),
        Err(error) => return Err(error).context("cannot read the config file"),
    };
    let new = edit(&old, settings, keys)?;
    let directory = target
        .parent()
        .context("no directory for the config file")?;
    fs::create_dir_all(directory)
        .with_context(|| format!("cannot create {}", directory.display()))?;
    // Written completely before it replaces the old file.
    let temporary = target.with_extension(format!("toml.{}", std::process::id()));
    let written = fs::write(&temporary, new).and_then(|()| {
        if let Ok(old) = fs::metadata(&target) {
            fs::set_permissions(&temporary, old.permissions())?;
        }
        fs::rename(&temporary, &target)
    });
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written.with_context(|| format!("cannot write {}", target.display()))
}

fn edit(text: &str, settings: &Settings, keys: &[&str]) -> Result<String> {
    let mut document: DocumentMut = text.parse().context("the config file is not valid")?;
    for key in keys {
        let Some(mut value) = value(settings, key) else {
            continue;
        };
        match document.get_mut(key).and_then(|item| item.as_value_mut()) {
            Some(old) => {
                *value.decor_mut() = old.decor().clone();
                *old = value;
            }
            None => {
                document.insert(key, toml_edit::value(value));
            }
        }
    }
    let text = document.to_string();
    // The file could have been changed by hand since the start.
    Config::parse(&text).context("the config file is not valid")?;
    Ok(text)
}

fn value(settings: &Settings, key: &str) -> Option<Value> {
    Some(match key {
        // Rounded, because the duration has turned 0.1 into something longer.
        "interval" => ((settings.interval.as_secs_f64() * 1000.0).round() / 1000.0).into(),
        "theme" => settings.theme.as_str().into(),
        "theme_background" => settings.theme_background.into(),
        "color" => settings.color.name().into(),
        "symbols" => settings.symbols.name().into(),
        "preset" => settings.preset.as_str().into(),
        "tree" => settings.tree.into(),
        "groups" => settings.groups.into(),
        "sort" => settings.sort.name().into(),
        "notifications" => settings.notifications.into(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::app::SortKey;
    use crate::config::ColorChoice;

    fn settings() -> Settings {
        Settings {
            interval: Duration::from_millis(200),
            theme: "nord".into(),
            color: ColorChoice::Ansi256,
            sort: SortKey::Memory,
            ..Settings::default()
        }
    }

    #[test]
    fn comments_and_other_keys_stay() {
        let old = "# mine\ninterval = 5 # slow\n\n[link_speed]\nwlan0 = 100 # cheap router\n";
        let new = edit(old, &settings(), &["interval", "theme"]).unwrap();
        let expected = "# mine\ninterval = 0.2 # slow\ntheme = \"nord\"\n\n\
                        [link_speed]\nwlan0 = 100 # cheap router\n";
        assert_eq!(new, expected);
    }

    #[test]
    fn saved_settings_are_read_again() {
        let keys = [
            "interval",
            "theme",
            "theme_background",
            "color",
            "symbols",
            "preset",
            "tree",
            "groups",
            "sort",
            "notifications",
        ];
        let text = edit(TEMPLATE, &settings(), &keys).unwrap();
        assert_eq!(Config::parse(&text).unwrap().settings, settings());
        assert_eq!(text.lines().count(), TEMPLATE.lines().count());
    }

    #[test]
    fn broken_file_is_not_overwritten() {
        assert!(edit("interval = = 1", &settings(), &["theme"]).is_err());
        assert!(edit("unknown = 1", &settings(), &["theme"]).is_err());
    }

    #[test]
    fn new_file_and_link() {
        let directory = std::env::temp_dir().join(format!("rattop-save-{}", std::process::id()));
        let real = directory.join("dotfiles/config.toml");
        save(&real, &settings(), &["theme"]).unwrap();
        assert!(
            fs::read_to_string(&real)
                .unwrap()
                .contains("theme = \"nord\"")
        );
        let link = directory.join("config.toml");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        save(&link, &settings(), &["sort"]).unwrap();
        assert!(link.is_symlink());
        assert!(
            fs::read_to_string(&real)
                .unwrap()
                .contains("sort = \"memory\"")
        );
        assert_eq!(fs::read_dir(real.parent().unwrap()).unwrap().count(), 1);
        fs::remove_dir_all(directory).unwrap();
    }
}
