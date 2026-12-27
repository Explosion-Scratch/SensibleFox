//! Seeds SensibleFox's preferences into the profile's prefs.js.
//!
//! They are deliberately NOT installed as user.js: Firefox re-applies user.js
//! on every launch, which silently reverts anything the user changed in
//! Settings. prefs.js is where Firefox stores the user's own choices, so
//! values written there once are ordinary, permanently changeable settings.

use console::style;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

const USER_JS: &str = include_str!("../generated/user.js");

/// First-line banner text identifying a user.js written by older versions.
const LEGACY_USER_JS_BANNER: &str = "sensiblefox — opinionated Firefox preferences";

/// Copy of the prefs last seeded into this profile. Comparing it with
/// prefs.js on update tells our untouched values from the user's edits.
const SEED_SNAPSHOT: &str = ".sensiblefox-prefs";

/// Firefox's own defaults for prefs we ship. Tells a pref the user reset from
/// one Firefox left out of prefs.js because our value matched its default.
const STOCK_PREFS: &str = include_str!("../assets/stock-prefs.js");

/// First line of snapshots written since the policies below were dropped.
/// A snapshot without it gets the one-time `Missing::Repair` treatment.
const SNAPSHOT_MARKER: &str = "// sensiblefox-snapshot 2";

/// Prefs that older versions also set through enterprise policies. Firefox
/// doesn't save a value that matches a policy-set default, so these vanished
/// from prefs.js and reverted to stock once the policies were removed.
const FORMER_POLICY_PREFS: &[&str] = &[
    "browser.aboutaddons.novaThemesPickerEnabled",
    "browser.newtabpage.activity-stream.nova.enabled",
    "browser.nova.enabled",
    "browser.places.speculativeConnect.enabled",
    "browser.shell.checkDefaultBrowser",
    "browser.urlbar.quicksuggest.ampTopPickUseNovaIconSize",
    "browser.urlbar.speculativeConnect.enabled",
    "datareporting.healthreport.uploadEnabled",
    "datareporting.policy.dataSubmissionEnabled",
    "datareporting.usage.uploadEnabled",
    "extensions.pocket.enabled",
    "identity.fxaccounts.enabled",
    "network.dns.disablePrefetch",
    "network.dns.disablePrefetchFromHTTPS",
    "network.http.response.timeout",
    "network.preconnect",
    "network.prefetch-next",
    "pdfjs.enableNova",
    "toolkit.telemetry.archive.enabled",
];

/// What to do with a pref we seeded before that is absent from prefs.js.
#[derive(Clone, Copy, PartialEq)]
enum Missing {
    /// Leave it alone if the user reset it, otherwise re-apply it.
    Infer,
    /// Like `Infer`, but also re-apply the former policy prefs.
    Repair,
    /// Migrating from user.js, where Firefox may never have saved it.
    Apply,
}

pub fn seed(profile_path: &Path) -> Result<(), String> {
    let prefs_js = profile_path.join("prefs.js");
    let snapshot = profile_path.join(SEED_SNAPSHOT);
    let user_js = profile_path.join("user.js");

    let current = read_optional(&prefs_js)?;
    let legacy = read_optional(&user_js)?.filter(|t| t.contains(LEGACY_USER_JS_BANNER));
    let baseline = match &legacy {
        Some(text) => Some(text.clone()),
        None => read_optional(&snapshot)?,
    };

    let missing = match &baseline {
        _ if legacy.is_some() => Missing::Apply,
        Some(text) if !text.starts_with(SNAPSHOT_MARKER) => Missing::Repair,
        _ => Missing::Infer,
    };

    let (body, applied, kept) = merge(
        current.as_deref().unwrap_or(""),
        baseline.as_deref(),
        USER_JS,
        missing,
    );

    let tmp = prefs_js.with_extension("js.sensiblefox-tmp");
    fs::write(&tmp, body).map_err(|e| format!("failed to write prefs.js temp: {e}"))?;
    fs::rename(&tmp, &prefs_js).map_err(|e| format!("failed to replace prefs.js: {e}"))?;
    fs::write(&snapshot, format!("{SNAPSHOT_MARKER}\n{USER_JS}"))
        .map_err(|e| format!("failed to write pref snapshot: {e}"))?;

    // Renamed rather than deleted, in case the user added lines of their own.
    // A user.js that isn't ours is left alone.
    if legacy.is_some() {
        fs::rename(&user_js, profile_path.join("user.js.sensiblefox-old"))
            .map_err(|e| format!("failed to retire old user.js: {e}"))?;
    }

    println!(
        "  {} Applied {} preferences, kept {} changed by you",
        style("✓").green(),
        applied,
        kept
    );
    Ok(())
}

fn read_optional(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("failed to read {}: {e}", path.display())),
    }
}

/// Merge `new` into the contents of prefs.js. Returns the new contents, the
/// number of prefs written, and the number of user-changed prefs preserved.
///
/// With a baseline, a pref only changes when SensibleFox changed its value
/// and the user did not. `missing` decides about prefs absent from prefs.js:
/// one whose seeded value differed from Firefox's default must have been reset
/// by the user. Any other may just not have been saved, so it is written again
/// in case a Firefox update changed the default.
fn merge(
    current: &str,
    baseline: Option<&str>,
    new: &str,
    missing: Missing,
) -> (String, usize, usize) {
    let cur = parse_prefs(current);
    let old = parse_prefs(baseline.unwrap_or(""));
    let new = parse_prefs(new);
    let stock = parse_prefs(STOCK_PREFS);

    // Keys whose existing prefs.js line is replaced or dropped.
    let mut discard: HashSet<&str> = HashSet::new();
    let mut set: Vec<(&str, &str)> = Vec::new();
    let mut kept = 0usize;

    for (&key, &value) in &new {
        let apply = match (old.get(key), cur.get(key)) {
            (None, _) => true,
            (Some(old_value), None) => {
                let user_reset = stock.get(key).is_some_and(|s| s != old_value);
                !user_reset
                    || missing == Missing::Apply
                    || (missing == Missing::Repair && FORMER_POLICY_PREFS.contains(&key))
            }
            (Some(old_value), Some(cur_value)) => old_value == cur_value,
        };
        if !apply {
            kept += 1;
        } else if cur.get(key) != Some(&value) {
            discard.insert(key);
            set.push((key, value));
        }
    }
    // Prefs SensibleFox no longer ships fall back to Firefox's default.
    for (&key, value) in &old {
        if !new.contains_key(key) && cur.get(key) == Some(value) {
            discard.insert(key);
        }
    }

    set.sort_unstable();
    let mut out = String::with_capacity(current.len());
    for line in current.lines() {
        if user_pref_key_from_line(line).is_some_and(|k| discard.contains(k)) {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    for (key, value) in &set {
        out.push_str(&format!("user_pref(\"{key}\", {value});\n"));
    }
    (out, set.len(), kept)
}

/// Map each active user_pref key to its raw value (last write wins).
fn parse_prefs(src: &str) -> HashMap<&str, &str> {
    src.lines()
        .filter_map(|line| {
            let key = user_pref_key_from_line(line)?;
            Some((key, user_pref_value_from_line(line, key)?))
        })
        .collect()
}

/// Raw value text of a user_pref line, excluding any trailing comment.
fn user_pref_value_from_line<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let after_key = &line[line.find(key)? + key.len() + 1..];
    let value = after_key.trim_start().strip_prefix(',')?.trim_start();
    let quote = value.chars().next()?;
    if quote != '"' && quote != '\'' {
        return Some(value[..value.find(')')?].trim_end());
    }
    let mut escaped = false;
    for (i, c) in value.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == quote {
            return Some(&value[..=i]);
        }
    }
    None
}

fn user_pref_key_from_line(line: &str) -> Option<&str> {
    let t = line.trim_start();
    if t.starts_with("//") {
        return None;
    }
    let start = t.find("user_pref(")?;
    let mut i = start + "user_pref(".len();
    let bytes = t.as_bytes();
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    i += 1;
    let key_start = i;
    while i < bytes.len() && bytes[i] != b'"' {
        i += 1;
    }
    if i <= key_start {
        return None;
    }
    t.get(key_start..i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_user_pref_key_skips_comments() {
        assert_eq!(
            user_pref_key_from_line(r#"user_pref("browser.urlbar.suggest.searches", false);"#),
            Some("browser.urlbar.suggest.searches")
        );
        assert_eq!(
            user_pref_key_from_line(r#"//user_pref("foo.bar", true);"#),
            None
        );
    }

    #[test]
    fn parses_values_with_comments_and_escapes() {
        let prefs = parse_prefs(
            "user_pref(\"a\", 20); // 20 MB (big)\nuser_pref(\"b\", \"x \\\"y\\\"); z\");\n",
        );
        assert_eq!(prefs["a"], "20");
        assert_eq!(prefs["b"], "\"x \\\"y\\\"); z\"");
    }

    #[test]
    fn every_shipped_pref_parses() {
        let lines = USER_JS
            .lines()
            .filter(|l| user_pref_key_from_line(l).is_some())
            .count();
        assert_eq!(parse_prefs(USER_JS).len(), lines);
    }

    #[test]
    fn update_keeps_user_changes() {
        let old = "user_pref(\"dns\", 2);\nuser_pref(\"tuned\", 1);\nuser_pref(\"gone\", 1);\nuser_pref(\"identity.fxaccounts.enabled\", false);\nuser_pref(\"browser.nova.enabled\", false);\n";
        let new = "user_pref(\"dns\", 3);\nuser_pref(\"tuned\", 9);\nuser_pref(\"identity.fxaccounts.enabled\", false);\nuser_pref(\"browser.nova.enabled\", false);\nuser_pref(\"added\", true);\n";
        let cur = "user_pref(\"dns\", 5);\nuser_pref(\"tuned\", 1);\nuser_pref(\"gone\", 1);\nuser_pref(\"mine\", 7);\n";

        let (out, applied, kept) = merge(cur, Some(old), new, Missing::Infer);
        let prefs = parse_prefs(&out);
        assert_eq!(prefs["dns"], "5");
        assert_eq!(prefs["tuned"], "9");
        assert_eq!(prefs["added"], "true");
        assert_eq!(prefs["mine"], "7");
        assert!(!prefs.contains_key("gone"));
        // Sync is on in stock Firefox, so its absence means the user enabled it.
        assert!(!prefs.contains_key("identity.fxaccounts.enabled"));
        // Nova is off in stock Firefox, so Firefox just didn't save our value.
        assert_eq!(prefs["browser.nova.enabled"], "false");
        assert_eq!((applied, kept), (3, 2));
    }

    #[test]
    fn repair_restores_former_policy_and_changed_prefs() {
        let old = "user_pref(\"identity.fxaccounts.enabled\", false);\nuser_pref(\"changed\", 1);\nuser_pref(\"network.trr.mode\", 2);\n";
        let new = "user_pref(\"identity.fxaccounts.enabled\", false);\nuser_pref(\"changed\", 2);\nuser_pref(\"network.trr.mode\", 2);\n";

        let (out, applied, kept) = merge("", Some(old), new, Missing::Repair);
        let prefs = parse_prefs(&out);
        assert_eq!(prefs["identity.fxaccounts.enabled"], "false");
        assert_eq!(prefs["changed"], "2");
        assert!(!prefs.contains_key("network.trr.mode"));
        assert_eq!((applied, kept), (2, 1));
    }

    #[test]
    fn repaired_prefs_are_all_shipped() {
        let shipped = parse_prefs(USER_JS);
        for key in FORMER_POLICY_PREFS {
            assert!(shipped.contains_key(key), "{key}");
        }
    }
}
