use std::collections::HashSet;

use disk_core::{Entry, EntryAttrs, EntryKind};
use serde::{Deserialize, Serialize};

pub const RULE_SCHEMA_VERSION: u32 = 1;

const MIB: u64 = 1024 * 1024;

fn default_true() -> bool {
    true
}

fn default_schema_version() -> u32 {
    RULE_SCHEMA_VERSION
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleTarget {
    Files,
    Dirs,
}

/// One declarative cleanup rule. All non-empty criteria are ANDed together; values inside a
/// list are ORed. Rules never grant permission to touch reparse points, cloud placeholders,
/// or unreadable entries — the planner always skips those before consulting rules.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// Stable identifier, `[a-z0-9_-]+`.
    pub id: String,
    /// Short human label shown in the UI.
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub target: RuleTarget,
    /// Glob patterns over the path relative to the scan root, `/` separated. `*` and `?`
    /// match within one segment; `**` matches zero or more segments.
    #[serde(default)]
    pub path_globs: Vec<String>,
    /// Wildcard patterns over the entry's own name (files) or folder name (dirs).
    #[serde(default)]
    pub names: Vec<String>,
    /// File extensions without the dot, e.g. `tmp`, `log`. Case-insensitive.
    #[serde(default)]
    pub extensions: Vec<String>,
    /// Wildcard patterns over the immediate parent folder's name.
    #[serde(default)]
    pub parent_names: Vec<String>,
    /// Minimum reclaimable size in bytes (aggregated size for folders).
    #[serde(default)]
    pub min_size_bytes: u64,
    /// Entry must be at least this old. For folders this uses the *newest* mtime anywhere
    /// in the subtree, so a folder still being written to is never proposed.
    #[serde(default)]
    pub min_age_days: u32,
    #[serde(default = "default_true")]
    pub skip_hidden: bool,
    #[serde(default = "default_true")]
    pub skip_system: bool,
}

impl Rule {
    pub fn needs_path(&self) -> bool {
        !self.path_globs.is_empty()
    }

    /// Metadata-only checks: target kind, attribute guards, age, and size.
    pub fn matches_meta(
        &self,
        entry: &Entry,
        parent_name: Option<&str>,
        effective_mtime: i64,
        size: u64,
        now_unix: u64,
    ) -> bool {
        let kind_ok = matches!(
            (self.target, entry.kind),
            (RuleTarget::Files, EntryKind::File) | (RuleTarget::Dirs, EntryKind::Dir)
        );
        if !kind_ok {
            return false;
        }
        if self.skip_hidden && entry.attrs.contains(EntryAttrs::HIDDEN) {
            return false;
        }
        if self.skip_system && entry.attrs.contains(EntryAttrs::SYSTEM) {
            return false;
        }
        if size < self.min_size_bytes {
            return false;
        }
        if self.min_age_days > 0 {
            let max_age = u64::from(self.min_age_days).saturating_mul(86_400);
            let Some(threshold) = now_unix.checked_sub(max_age) else {
                return false;
            };
            if effective_mtime <= 0 || effective_mtime as u64 >= threshold {
                return false;
            }
        }
        if !self.extensions.is_empty() {
            let Some(ext) = file_extension(&entry.name) else {
                return false;
            };
            if !self
                .extensions
                .iter()
                .any(|wanted| normalize_ext(wanted) == ext)
            {
                return false;
            }
        }
        if !self.names.is_empty() && !self.names.iter().any(|p| wildcard_match(p, &entry.name)) {
            return false;
        }
        if !self.parent_names.is_empty() {
            let Some(parent) = parent_name else {
                return false;
            };
            if !self.parent_names.iter().any(|p| wildcard_match(p, parent)) {
                return false;
            }
        }
        true
    }

    pub fn matches_path(&self, relative_path: &str) -> bool {
        self.path_globs
            .iter()
            .any(|pattern| path_matches_glob(pattern, relative_path))
    }

    fn validate(&self) -> Result<(), String> {
        let id = &self.id;
        if id.is_empty() || id.len() > 48 {
            return Err("id aturan harus 1..48 karakter".into());
        }
        if !id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        {
            return Err(format!(
                "id aturan '{id}' hanya boleh berisi a-z, 0-9, '-' dan '_'"
            ));
        }
        if self.name.trim().is_empty() {
            return Err(format!("aturan '{id}' tidak punya nama"));
        }
        let has_criteria = !self.path_globs.is_empty()
            || !self.names.is_empty()
            || !self.extensions.is_empty()
            || !self.parent_names.is_empty();
        if !has_criteria {
            return Err(format!(
                "aturan '{id}' tidak punya kriteria (path_globs/names/extensions/parent_names); \
                 aturan tanpa kriteria akan mencocokkan semuanya"
            ));
        }
        for pattern in self.names.iter().chain(&self.parent_names) {
            if pattern.is_empty() {
                return Err(format!("aturan '{id}' punya pola nama kosong"));
            }
            if pattern.contains(['/', '\\']) {
                return Err(format!(
                    "aturan '{id}': pola '{pattern}' tidak boleh berisi pemisah folder; \
                     gunakan path_globs untuk path"
                ));
            }
        }
        for pattern in &self.path_globs {
            if pattern.is_empty() {
                return Err(format!("aturan '{id}' punya path_globs kosong"));
            }
            if pattern.starts_with(['/', '\\']) || pattern.contains(':') {
                return Err(format!(
                    "aturan '{id}': path glob '{pattern}' harus relatif terhadap root scan"
                ));
            }
            if pattern
                .split(['/', '\\'])
                .any(|seg| seg == "." || seg == "..")
            {
                return Err(format!(
                    "aturan '{id}': path glob '{pattern}' tidak boleh memuat '.' atau '..'"
                ));
            }
        }
        for ext in &self.extensions {
            let normalized = normalize_ext(ext);
            if normalized.is_empty()
                || normalized.contains(['*', '?', '/', '\\', ' '])
                || normalized.contains('.')
            {
                return Err(format!(
                    "aturan '{id}': ekstensi '{ext}' tidak valid (contoh: tmp, log, exe)"
                ));
            }
        }
        Ok(())
    }
}

/// A rule pack as stored in JSON (`clean rules --format json` prints the built-in one).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleSet {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub rules: Vec<Rule>,
}

impl RuleSet {
    pub fn builtin() -> Self {
        let rule = |id: &str,
                    name: &str,
                    description: &str,
                    target: RuleTarget,
                    configure: &dyn Fn(&mut Rule)| {
            let mut r = Rule {
                id: id.into(),
                name: name.into(),
                description: description.into(),
                enabled: true,
                target,
                path_globs: Vec::new(),
                names: Vec::new(),
                extensions: Vec::new(),
                parent_names: Vec::new(),
                min_size_bytes: 0,
                min_age_days: 0,
                skip_hidden: true,
                skip_system: true,
            };
            configure(&mut r);
            r
        };

        let browser_cache_globs: Vec<String> = [
            "**/AppData/Local/Google/Chrome/User Data/*/Cache",
            "**/AppData/Local/Google/Chrome/User Data/*/Code Cache",
            "**/AppData/Local/Google/Chrome/User Data/*/GPUCache",
            "**/AppData/Local/Microsoft/Edge/User Data/*/Cache",
            "**/AppData/Local/Microsoft/Edge/User Data/*/Code Cache",
            "**/AppData/Local/Microsoft/Edge/User Data/*/GPUCache",
            "**/AppData/Local/BraveSoftware/Brave-Browser/User Data/*/Cache",
            "**/AppData/Local/BraveSoftware/Brave-Browser/User Data/*/Code Cache",
            "**/AppData/Local/BraveSoftware/Brave-Browser/User Data/*/GPUCache",
            "**/AppData/Local/Mozilla/Firefox/Profiles/*/cache2",
            "**/AppData/Local/Mozilla/Firefox/Profiles/*/startupCache",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();

        let rules = vec![
            rule(
                "temp-files",
                "Berkas sementara",
                "Berkas .tmp/.temp/.part/.crdownload/.partial yang berumur minimal 2 hari.",
                RuleTarget::Files,
                &|r| {
                    r.extensions = ["tmp", "temp", "part", "crdownload", "partial"]
                        .iter()
                        .map(|s| s.to_string())
                        .collect();
                    r.min_age_days = 2;
                },
            ),
            rule(
                "office-lock-files",
                "Berkas kunci Office",
                "Berkas sementara ~$* milik Office yang tertinggal minimal 2 hari.",
                RuleTarget::Files,
                &|r| {
                    r.names = vec!["~$*".into()];
                    r.min_age_days = 2;
                },
            ),
            rule(
                "browser-cache",
                "Cache browser",
                "Folder cache Chrome, Edge, Brave, dan Firefox yang tidak tersentuh minimal 1 hari.",
                RuleTarget::Dirs,
                &|r| {
                    r.path_globs = browser_cache_globs.clone();
                    r.min_age_days = 1;
                },
            ),
            rule(
                "windows-temp",
                "Temp Windows",
                "Berkas di Windows\\Temp yang berumur minimal 2 hari.",
                RuleTarget::Files,
                &|r| {
                    r.path_globs = vec!["**/Windows/Temp/**".into()];
                    r.min_age_days = 2;
                    r.skip_hidden = false;
                    r.skip_system = false;
                },
            ),
            rule(
                "windows-update-cache",
                "Unduhan Windows Update",
                "Berkas cache Windows Update (SoftwareDistribution\\Download) minimal 3 hari.",
                RuleTarget::Files,
                &|r| {
                    r.path_globs = vec!["**/Windows/SoftwareDistribution/Download/**".into()];
                    r.min_age_days = 3;
                    r.skip_hidden = false;
                    r.skip_system = false;
                },
            ),
            rule(
                "windows-old",
                "Windows.old",
                "Folder instalasi Windows lama; biasanya butuh hak admin untuk dipindahkan.",
                RuleTarget::Dirs,
                &|r| {
                    r.path_globs = vec!["**/Windows.old".into()];
                    r.min_age_days = 1;
                    r.skip_hidden = false;
                    r.skip_system = false;
                },
            ),
            rule(
                "crash-dumps",
                "Crash dump",
                "Berkas .dmp/.mdmp/.hdmp minimal 1 MiB yang berumur lebih dari 14 hari.",
                RuleTarget::Files,
                &|r| {
                    r.extensions = ["dmp", "mdmp", "hdmp"].iter().map(|s| s.to_string()).collect();
                    r.min_size_bytes = MIB;
                    r.min_age_days = 14;
                },
            ),
            rule(
                "old-logs",
                "Log besar yang lama",
                "Berkas .log/.etl minimal 5 MiB yang tidak diubah lebih dari 30 hari.",
                RuleTarget::Files,
                &|r| {
                    r.extensions = ["log", "etl"].iter().map(|s| s.to_string()).collect();
                    r.min_size_bytes = 5 * MIB;
                    r.min_age_days = 30;
                },
            ),
            rule(
                "old-installers",
                "Installer lama di Downloads",
                "Berkas installer minimal 20 MiB di folder Downloads yang berumur lebih dari 30 hari.",
                RuleTarget::Files,
                &|r| {
                    r.path_globs = vec!["**/Downloads/**".into()];
                    r.extensions = ["exe", "msi", "msix", "iso", "img", "dmg", "pkg"]
                        .iter()
                        .map(|s| s.to_string())
                        .collect();
                    r.min_size_bytes = 20 * MIB;
                    r.min_age_days = 30;
                },
            ),
        ];

        Self {
            schema_version: RULE_SCHEMA_VERSION,
            rules,
        }
    }

    pub fn from_json_str(json: &str) -> Result<Self, String> {
        // Files saved by Windows editors often start with a UTF-8 BOM, which serde_json
        // refuses; tolerate it (and surrounding whitespace) for rule packs.
        let json = json.trim_start_matches('\u{feff}').trim_start();
        let set: RuleSet =
            serde_json::from_str(json).map_err(|e| format!("aturan tidak valid: {e}"))?;
        set.validate()?;
        Ok(set)
    }

    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != RULE_SCHEMA_VERSION {
            return Err(format!(
                "schema_version aturan {} tidak didukung (harus {RULE_SCHEMA_VERSION})",
                self.schema_version
            ));
        }
        let mut seen = HashSet::new();
        for rule in &self.rules {
            rule.validate()?;
            if !seen.insert(rule.id.as_str()) {
                return Err(format!("id aturan ganda: '{}'", rule.id));
            }
        }
        Ok(())
    }

    /// Keeps only the listed rule ids (in rule-set order). Unknown ids are an error rather
    /// than silently ignored so a typo cannot quietly change what gets cleaned.
    pub fn only_ids(&self, ids: &[String]) -> Result<Self, String> {
        if ids.is_empty() {
            return Ok(self.clone());
        }
        let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
        for id in &wanted {
            if !self.rules.iter().any(|r| r.id == *id) {
                return Err(format!(
                    "aturan tidak dikenal: '{id}' (lihat `disktool clean rules`)"
                ));
            }
        }
        Ok(Self {
            schema_version: self.schema_version,
            rules: self
                .rules
                .iter()
                .filter(|r| wanted.contains(r.id.as_str()))
                .cloned()
                .collect(),
        })
    }
}

fn normalize_ext(ext: &str) -> String {
    ext.trim_start_matches('.').to_ascii_lowercase()
}

fn file_extension(name: &str) -> Option<String> {
    let (_, ext) = name.rsplit_once('.')?;
    if ext.is_empty() {
        None
    } else {
        Some(ext.to_ascii_lowercase())
    }
}

/// Case-insensitive wildcard match where `*` matches any run of characters and `?` matches
/// exactly one character. Classic iterative backtracking, O(n·m) worst case.
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut mark = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Match a `/`-separated relative path against a glob whose `**` segments match zero or
/// more whole segments. Matching is case-insensitive (Windows semantics).
pub fn path_matches_glob(pattern: &str, relative_path: &str) -> bool {
    let pat: Vec<&str> = pattern
        .split(['/', '\\'])
        .filter(|s| !s.is_empty())
        .collect();
    let path: Vec<&str> = relative_path
        .split(['/', '\\'])
        .filter(|s| !s.is_empty())
        .collect();

    // `pi * (path.len() + 1) + ti` memo: 0 unknown, 1 false, 2 true.
    let width = path.len() + 1;
    let mut memo = vec![0u8; (pat.len() + 1) * width];
    fn go(
        pat: &[&str],
        path: &[&str],
        pi: usize,
        ti: usize,
        width: usize,
        memo: &mut [u8],
    ) -> bool {
        let slot = pi * width + ti;
        if memo[slot] != 0 {
            return memo[slot] == 2;
        }
        let result = if pi == pat.len() {
            ti == path.len()
        } else if pat[pi] == "**" {
            // Skip the `**`, or consume one path segment and keep the `**` active.
            go(pat, path, pi + 1, ti, width, memo)
                || (ti < path.len() && go(pat, path, pi, ti + 1, width, memo))
        } else {
            ti < path.len()
                && wildcard_match(pat[pi], path[ti])
                && go(pat, path, pi + 1, ti + 1, width, memo)
        };
        memo[slot] = if result { 2 } else { 1 };
        result
    }

    go(&pat, &path, 0, 0, width, &mut memo)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_basics() {
        assert!(wildcard_match("~$*", "~$laporan.docx"));
        assert!(wildcard_match("*.TMP", "foo.tmp"));
        assert!(wildcard_match("a?c", "ABC"));
        assert!(!wildcard_match("a?c", "abbc"));
        assert!(wildcard_match("*", "anything"));
        assert!(!wildcard_match("", "x"));
        assert!(wildcard_match("", ""));
        assert!(wildcard_match("a*b*c", "aXXbYYc"));
        assert!(!wildcard_match("a*b*c", "aXXbYY"));
    }

    #[test]
    fn glob_double_star_matches_zero_or_more_segments() {
        let p = "**/AppData/Local/Google/Chrome/User Data/*/Cache";
        assert!(path_matches_glob(
            p,
            "Users/bob/AppData/Local/Google/Chrome/User Data/Default/Cache"
        ));
        assert!(path_matches_glob(
            p,
            "AppData/Local/Google/Chrome/User Data/Profile 1/Cache"
        ));
        assert!(!path_matches_glob(
            p,
            "Users/bob/AppData/Local/Google/Chrome/User Data/Default/Cache/Cache_Data"
        ));
        assert!(!path_matches_glob(
            p,
            "Users/bob/AppData/Local/Google/Chrome/User Data/Cache"
        ));
        assert!(path_matches_glob(
            "**/Downloads/**",
            "Users/bob/Downloads/sub/setup.exe"
        ));
        assert!(path_matches_glob("**/Downloads/**", "Downloads/setup.exe"));
        assert!(path_matches_glob("**/Downloads/**", "Users/bob/Downloads")); // trailing ** = zero segments
        assert!(!path_matches_glob(
            "**/Downloads/**",
            "Users/bob/DownloadsOld/setup.exe"
        ));
        assert!(path_matches_glob("**/Windows.old", "Windows.old"));
        assert!(path_matches_glob("**/Windows.old", "x/Windows.old"));
        assert!(path_matches_glob(
            r"Users\*\Downloads",
            "users/BOB/downloads"
        ));
        assert!(path_matches_glob("**", "a/b/c"));
        assert!(path_matches_glob("**", ""));
    }

    #[test]
    fn builtin_rules_are_valid_and_roundtrip() {
        let set = RuleSet::builtin();
        set.validate().unwrap();
        let json = set.to_json_pretty();
        let parsed = RuleSet::from_json_str(&json).unwrap();
        assert_eq!(parsed.rules.len(), set.rules.len());
        assert!(parsed.rules.iter().any(|r| r.id == "temp-files"));
        assert!(parsed.rules.iter().any(|r| r.id == "browser-cache"));
    }

    #[test]
    fn validation_rejects_unsafe_or_broken_rules() {
        let base = || RuleSet::builtin().rules[0].clone();

        let mut r = base();
        r.extensions.clear();
        let err = RuleSet {
            schema_version: 1,
            rules: vec![r],
        }
        .validate()
        .unwrap_err();
        assert!(err.contains("tidak punya kriteria"), "{err}");

        let mut r = base();
        r.path_globs = vec!["C:/Windows/Temp/**".into()];
        assert!(RuleSet {
            schema_version: 1,
            rules: vec![r]
        }
        .validate()
        .is_err());

        let mut r = base();
        r.path_globs = vec!["../outside".into()];
        assert!(RuleSet {
            schema_version: 1,
            rules: vec![r]
        }
        .validate()
        .is_err());

        let mut r = base();
        r.extensions = vec!["*.tmp".into()];
        assert!(RuleSet {
            schema_version: 1,
            rules: vec![r]
        }
        .validate()
        .is_err());

        let mut r = base();
        r.id = "Bad ID".into();
        assert!(RuleSet {
            schema_version: 1,
            rules: vec![r]
        }
        .validate()
        .is_err());

        let dup = RuleSet {
            schema_version: 1,
            rules: vec![base(), base()],
        };
        assert!(dup.validate().unwrap_err().contains("ganda"));

        let wrong_schema = RuleSet {
            schema_version: 9,
            rules: vec![base()],
        };
        assert!(wrong_schema.validate().is_err());

        // Unknown fields must be rejected so a typo like `extention` never silently widens a rule.
        let mut v = serde_json::to_value(base()).unwrap();
        v.as_object_mut()
            .unwrap()
            .insert("extention".into(), serde_json::json!(["tmp"]));
        assert!(RuleSet::from_json_str(
            &serde_json::json!({"schema_version": 1, "rules": [v]}).to_string()
        )
        .is_err());
    }

    #[test]
    fn only_ids_filters_and_rejects_unknown() {
        let set = RuleSet::builtin();
        let picked = set
            .only_ids(&["old-logs".into(), "temp-files".into()])
            .unwrap();
        let ids: Vec<&str> = picked.rules.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["temp-files", "old-logs"]);
        assert!(set.only_ids(&["nope".into()]).is_err());
        assert_eq!(set.only_ids(&[]).unwrap().rules.len(), set.rules.len());
    }
}
