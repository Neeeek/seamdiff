//! The plugin's folders and its config.env.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

use super::api::{herdr_bin, plugin_id};

/// The plugin directories herdr gives its actions and panes. `open-pane`
/// run from a script or a key binding gets none: they are worked out the
/// way herdr lays them out (set once, by `open_pane`).
pub(super) struct Dirs {
    state: Option<PathBuf>,
    config: Option<PathBuf>,
}

pub(super) static OUTSIDE_PLUGIN: OnceLock<Dirs> = OnceLock::new();

pub(super) fn home() -> Option<PathBuf> {
    env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

pub(super) fn xdg(var: &str, fallback: &str) -> Option<PathBuf> {
    env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| Some(home()?.join(fallback)))
}

pub(super) fn outside_plugin_dirs() -> Dirs {
    let id = plugin_id();
    let state = xdg("XDG_STATE_HOME", ".local/state").map(|s| s.join("herdr/plugins").join(&id));
    let config = Command::new(herdr_bin())
        .args(["plugin", "config-dir", &id])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
        .filter(|p| p.is_absolute());
    Dirs { state, config }
}

fn config_dir() -> Option<PathBuf> {
    env::var_os("HERDR_PLUGIN_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| OUTSIDE_PLUGIN.get()?.config.clone())
}

/// `KEY=VALUE` lines from the plugin's config.env (see `herdr plugin config-dir`).
pub(super) fn config(key: &str) -> Option<String> {
    let dir = config_dir()?;
    let text = fs::read_to_string(dir.join("config.env")).ok()?;
    config_value(&text, key)
}

/// The value of `key` in config.env text. As in a shell, `#` after a blank
/// starts a comment, and quotes keep what they hold as it is.
fn config_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let l = l.trim();
        if l.starts_with('#') {
            return None;
        }
        let (k, v) = l.split_once('=')?;
        if k.trim() != key {
            return None;
        }
        let v = v.trim_start();
        if let Some(q) = v.chars().next().filter(|c| *c == '"' || *c == '\'')
            && let Some(end) = v[1..].find(q)
        {
            return Some(v[1..1 + end].to_string());
        }
        let end = v
            .char_indices()
            .find(|&(i, c)| c == '#' && v[..i].ends_with(char::is_whitespace))
            .map_or(v.len(), |(i, _)| i);
        Some(v[..end].trim_end().to_string())
    })
}

pub(crate) fn state_dir() -> Option<PathBuf> {
    let dir = env::var_os("HERDR_PLUGIN_STATE_DIR")
        .map(PathBuf::from)
        .or_else(|| OUTSIDE_PLUGIN.get()?.state.clone())?;
    fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// SeamDiff's own state folder, the same in herdr, in Claude Code and in a
/// plain terminal, so that they share what is in it.
pub(crate) fn own_state_dir() -> Option<PathBuf> {
    Some(xdg("XDG_STATE_HOME", ".local/state")?.join("seamdiff"))
}

/// Adds `--fetch` to the arguments of a review when config.env asks for it
/// (`fetch`), but not to two files (`--files`): first, so that it stays an
/// option whatever follows a `--`.
pub(super) fn add_fetch(args: &mut Vec<String>) {
    let configured = config("fetch").is_some_and(|v| truthy(&v));
    fetch_first(args, configured);
}

fn fetch_first(args: &mut Vec<String>, configured: bool) {
    let has = |a: &str| args.iter().any(|x| x == a);
    if configured && !has("--files") && !has("--fetch") {
        args.insert(0, "--fetch".into());
    }
}

/// The tab width config.env sets (`tab_width`), for reviews not told one.
pub(crate) fn tab_width() -> Option<usize> {
    crate::render::tab_width(&config("tab_width")?)
}

/// Whether config.env wraps long lines (`wrap`).
pub(crate) fn wrap() -> bool {
    config("wrap").is_some_and(|v| truthy(&v))
}

/// Where config.env puts the focus at first (`focus`), for reviews not told.
pub(crate) fn focus() -> Option<crate::app::Focus> {
    crate::app::Focus::parse(&config("focus")?)
}

pub(super) fn truthy(v: &str) -> bool {
    matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// The arguments of `seamdiff embed`, after those config.env adds to every
/// review (`args`, `fetch`), as `open-pane` adds them.
pub fn embed_args(args: Vec<String>) -> Vec<String> {
    let _ = OUTSIDE_PLUGIN.set(outside_plugin_dirs());
    let mut all: Vec<String> = config("args")
        .map(|a| a.split_whitespace().map(String::from).collect())
        .unwrap_or_default();
    all.extend(args);
    add_fetch(&mut all);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example in the README, comments and all, reads as meant.
    #[test]
    fn config_comments_are_not_values() {
        let readme = include_str!("../../README.md");
        let start = readme.find("tab_position=next").unwrap();
        let block = &readme[start..start + readme[start..].find("```").unwrap()];
        let get = |k| config_value(block, k);
        assert_eq!(get("tab_position").as_deref(), Some("next"));
        assert_eq!(get("placement").as_deref(), Some("dock"));
        assert_eq!(get("args").as_deref(), Some("-w"));
        assert_eq!(get("fetch").as_deref(), Some("true"));
        assert_eq!(get("tab_width").as_deref(), Some("4"));
        assert_eq!(get("focus").as_deref(), Some("diff"));
        assert_eq!(get("wrap").as_deref(), Some("true"));
        assert_eq!(get("scan_depth").as_deref(), Some("2"));
        assert_eq!(
            get("repos").as_deref(),
            Some("~/work/shop/api:~/work/shop/web")
        );
        // A # inside a word, or in quotes, is part of the value.
        let text = "a=one#two\nb=\"x # y\"  # note\nc='z'\n# d=1\nd = 2 #";
        assert_eq!(config_value(text, "a").as_deref(), Some("one#two"));
        assert_eq!(config_value(text, "b").as_deref(), Some("x # y"));
        assert_eq!(config_value(text, "c").as_deref(), Some("z"));
        assert_eq!(config_value(text, "d").as_deref(), Some("2"));
        assert_eq!(config_value(text, "e"), None);
    }

    #[test]
    fn fetch_goes_first() {
        let v = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        let mut args = v("--branch -- main");
        fetch_first(&mut args, true);
        assert_eq!(args, v("--fetch --branch -- main"));
        let mut args = v("-w");
        fetch_first(&mut args, true);
        assert_eq!(args, v("--fetch -w"));
        // Not asked for, already there, or two files: left as it is.
        for (given, configured) in [
            ("--branch", false),
            ("--branch --fetch", true),
            ("--files a b", true),
        ] {
            let mut args = v(given);
            fetch_first(&mut args, configured);
            assert_eq!(args, v(given));
        }
    }
}
