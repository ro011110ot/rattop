//! The manual page. Options come from the command line parser and keys from the help
//! window, so neither can be forgotten.

use clap::CommandFactory;
use clap_mangen::Man;
use clap_mangen::roff::{Roff, bold, roman};

use crate::cli::Args;
use crate::ui::HELP;

const FILES: [(&str, &str); 3] = [
    (
        "~/.config/rattop/config.toml",
        "Settings. rattop --default-config prints a commented file with all defaults.",
    ),
    (
        "~/.config/rattop/themes",
        "Own themes in the format of btop, next to those in ~/.config/btop/themes and \
         /usr/share/btop/themes.",
    ),
    (
        "~/.local/state/rattop/rattop.log",
        "Warnings and errors, started anew when it exceeds 1 MiB.",
    ),
];

const RIGHTS: [&str; 3] = [
    "rattop needs no special rights. Without them, it shows the GPU usage of your own \
     processes only, no CPU power, and the disk usage of your own processes.",
    "The first two become complete with: sudo setcap cap_perfmon+ep <path to rattop>",
    "This right lets the program observe the performance of the whole system, including \
     processes of other users. rattop only reads the counters of the GPU and of the CPU power \
     with it. It allows no changes and gives no access to files. Everybody who can start this \
     file gets these values. An update replaces the file, so the command is needed again.",
];

const STATUS: &str = "0 after a normal end, 1 after an error, 2 for wrong options, and \
                      128 plus the number of the signal that ended it. With --serve, a \
                      signal is the normal end.";

pub fn page() -> std::io::Result<Vec<u8>> {
    let mut page = Vec::new();
    let man = Man::new(Args::command()).manual("User Commands");
    man.render_title(&mut page)?;
    man.render_name_section(&mut page)?;
    man.render_synopsis_section(&mut page)?;
    man.render_description_section(&mut page)?;
    man.render_options_section(&mut page)?;

    let mut rest = Roff::new();
    let (keys, words) = help();
    for (title, entries) in [("KEYS", keys), ("DISPLAY", words)] {
        section(&mut rest, title);
        for (key, text) in &entries {
            entry(&mut rest, key, text);
        }
    }
    section(&mut rest, "FILES");
    for (path, text) in FILES {
        entry(&mut rest, path, text);
    }
    section(&mut rest, "RIGHTS");
    for text in RIGHTS {
        rest.control("PP", []).text([roman(text)]);
    }
    section(&mut rest, "EXIT STATUS");
    rest.text([roman(STATUS)]);
    rest.to_writer(&mut page)?;
    Ok(page)
}

fn section(page: &mut Roff, title: &str) {
    page.control("SH", [title]);
}

fn entry(page: &mut Roff, name: &str, text: &str) {
    page.control("TP", [])
        .text([bold(name)])
        .text([roman(text)]);
}

type Entries = Vec<(&'static str, String)>;

/// Keys, and the meaning of words on the screen. Joins texts of several lines.
fn help() -> (Entries, Entries) {
    let mut groups = HELP.split(|entry| *entry == ("", ""));
    let words = groups.next_back().unwrap_or_default();
    let join = |lines: &mut dyn Iterator<Item = &(&'static str, &'static str)>| {
        let mut entries = Entries::new();
        for (key, text) in lines {
            match entries.last_mut() {
                Some((_, whole)) if key.is_empty() => {
                    whole.push(' ');
                    whole.push_str(text.trim());
                }
                _ => entries.push((key, (*text).to_owned())),
            }
        }
        entries
    };
    (join(&mut groups.flatten()), join(&mut words.iter()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contains_options_keys_and_rights() {
        let page = String::from_utf8(page().unwrap()).unwrap();
        for part in [".SH KEYS", ".SH DISPLAY", ".SH RIGHTS", "cap_perfmon"] {
            assert!(page.contains(part), "{part}");
        }
        for argument in Args::command().get_arguments() {
            let name = argument.get_long().unwrap_or_default().replace('-', "\\-");
            assert!(page.contains(&name), "{name}");
        }
    }

    #[test]
    fn help_is_split_and_joined() {
        let (keys, words) = help();
        assert_eq!(keys.last().unwrap().1, "quit");
        assert_eq!(words[0].0, "ALARM");
        let all = keys.iter().chain(&words);
        assert!(all.clone().all(|(key, _)| !key.is_empty()));
        assert!(all.clone().all(|(_, text)| !text.contains("  ")));
    }
}
