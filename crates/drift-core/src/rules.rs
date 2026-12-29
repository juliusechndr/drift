use std::collections::HashSet;
use std::fmt;
use std::path::Path;

use globset::{GlobBuilder, GlobMatcher};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::files::FileKind;

/// A legacy rules file or rule draft that could not be parsed or validated. The message is
/// written for the person editing a rule and is shown in the Rules view.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct RuleSetError(pub String);

/// Structured matcher configuration stored with a rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RuleMatchers {
    #[serde(default)]
    pub ext: Vec<String>,
    #[serde(default)]
    pub kind: Vec<FileKind>,
    #[serde(default)]
    pub name_contains: Option<String>,
    #[serde(default)]
    pub name_regex: Option<String>,
    #[serde(default)]
    pub name_glob: Option<String>,
    #[serde(default)]
    pub size_min: Option<u64>,
    #[serde(default)]
    pub size_max: Option<u64>,
}

fn default_true() -> bool {
    true
}

/// Editable fields submitted from the Rules UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleDraft {
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub destination: String,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default)]
    pub matchers: RuleMatchers,
}

/// One persisted rule, returned in evaluation order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: i64,
    pub name: String,
    pub enabled: bool,
    pub destination: String,
    pub filename: Option<String>,
    pub matchers: RuleMatchers,
}

/// What the Rules view renders: the persisted rules in evaluation order and an optional
/// legacy-import or database load warning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RulesState {
    pub rules: Vec<Rule>,
    pub error: Option<String>,
}

/// Display summary of one active rule, in evaluation order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleSummary {
    pub name: String,
    pub priority: i32,
    /// Human-readable description of the matchers, e.g. `extension: pdf · name matches /(?i)invoice/`.
    pub description: String,
    /// The destination template exactly as written.
    pub destination: String,
    /// The filename template as written, when one is set.
    pub filename: Option<String>,
}

/// The fields of a file that matchers look at.
#[derive(Debug, Clone, Copy)]
pub struct RuleInput<'a> {
    /// Whole file name, extension included (for example `Q3 Invoice.pdf`).
    pub name: &'a str,
    /// Lowercased extension without the dot, or empty.
    pub ext: &'a str,
    pub kind: FileKind,
    pub size_bytes: u64,
}

/// Values available to templates besides the date and home directory.
#[derive(Debug, Clone, Copy)]
pub struct TemplateContext<'a> {
    pub home: &'a Path,
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

/// Parses and compiles a `rules.toml` document. Convenience wrapper around [`RuleSet::parse`].
pub fn parse_rules(source: &str) -> Result<RuleSet, RuleSetError> {
    RuleSet::parse(source)
}

/// The winning rule for a file, with templates rendered. The destination string keeps
/// `/` separators as written in the rule; the caller adapts it to its platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleMatch {
    pub rule_name: String,
    pub priority: i32,
    pub destination: String,
    pub file_name: String,
}

/// A compiled, ordered set of rules. Evaluation checks rules from highest priority to
/// lowest, preserving declaration order for equal priorities, and returns the first
/// match.
#[derive(Debug, Clone)]
pub struct RuleSet {
    rules: Vec<CompiledRule>,
}

impl RuleSet {
    /// An empty set that never matches.
    pub fn empty() -> Self {
        Self { rules: Vec::new() }
    }

    /// Parses and compiles a `rules.toml` document. An empty document is a valid empty set.
    pub fn parse(source: &str) -> Result<Self, RuleSetError> {
        let raw: RawFile = toml::from_str(source)
            .map_err(|err| RuleSetError(format!("rules.toml is not valid: {err}")))?;
        Self::from_raw(raw)
    }

    /// Compiles persisted rules in their stored evaluation order. Disabled rules are skipped.
    pub fn from_rules(rules: &[Rule]) -> Result<Self, RuleSetError> {
        let total = rules.len();
        let mut compiled = Vec::new();
        for (index, rule) in rules.iter().enumerate() {
            if !rule.enabled {
                continue;
            }
            let priority = i32::try_from(total - index).unwrap_or(0);
            let compiled_rule = compile_parts(
                rule.name.clone(),
                rule.matchers.clone(),
                &rule.destination,
                rule.filename.clone(),
                priority,
            )
            .map_err(|message| RuleSetError(format!("rule `{}`: {message}", rule.name)))?;
            compiled.push(compiled_rule);
        }
        Ok(Self { rules: compiled })
    }

    fn from_raw(raw: RawFile) -> Result<Self, RuleSetError> {
        let mut rules = Vec::with_capacity(raw.rules.len());
        let mut names: HashSet<String> = HashSet::new();
        for (index, raw_rule) in raw.rules.into_iter().enumerate() {
            let display_name = raw_rule.name.trim().to_owned();
            let label = if display_name.is_empty() {
                format!("rule #{}", index + 1)
            } else {
                format!("rule #{} (`{display_name}`)", index + 1)
            };
            let priority = raw_rule.priority;
            let matchers = raw_rule
                .r#match
                .into_matchers()
                .map_err(|message| RuleSetError(format!("{label}: {message}")))?;
            let compiled = compile_parts(
                raw_rule.name,
                matchers,
                &raw_rule.destination,
                raw_rule.filename,
                priority,
            )
            .map_err(|message| RuleSetError(format!("{label}: {message}")))?;
            if !names.insert(compiled.name.to_lowercase()) {
                return Err(RuleSetError(format!(
                    "{label}: duplicate rule name `{}`",
                    compiled.name
                )));
            }
            rules.push(compiled);
        }
        // Stable sort: higher priority first, declaration order preserved for ties.
        rules.sort_by_key(|rule| std::cmp::Reverse(rule.priority));
        Ok(Self { rules })
    }

    pub fn len(&self) -> usize {
        self.rules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Checks that every destination renders to an absolute path for this platform and
    /// home directory. Rules whose destination cannot be resolved should be rejected at
    /// load time so a suggestion never points somewhere ambiguous.
    pub fn validate_paths(&self, home: &Path) -> Result<(), RuleSetError> {
        let context = TemplateContext {
            home,
            year: 2000,
            month: 1,
            day: 2,
        };
        let values = PlaceholderValues {
            stem: "file",
            ext: "txt",
            rule: "rule",
        };
        for rule in &self.rules {
            let rendered = rule.destination.render(&context, &values);
            if !Path::new(&rendered).is_absolute() {
                return Err(RuleSetError(format!(
                    "rule `{}`: destination `{}` does not resolve to an absolute path",
                    rule.name, rendered
                )));
            }
        }
        Ok(())
    }

    /// Returns the first rule (highest priority, then declaration order) whose matchers
    /// all accept `input`, with its templates rendered using `context`.
    pub fn evaluate(
        &self,
        input: &RuleInput<'_>,
        context: &TemplateContext<'_>,
    ) -> Option<RuleMatch> {
        for rule in &self.rules {
            if !rule.matchers.matches(input) {
                continue;
            }
            let destination = rule.destination.render(
                context,
                &PlaceholderValues {
                    stem: "file",
                    ext: "txt",
                    rule: &rule.name,
                },
            );
            let file_name = match &rule.filename {
                None => input.name.to_owned(),
                Some(template) => {
                    let stem = Path::new(input.name)
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .unwrap_or(input.name);
                    let rendered = template.render(
                        context,
                        &PlaceholderValues {
                            stem,
                            ext: input.ext,
                            rule: &rule.name,
                        },
                    );
                    if rendered.trim().is_empty() {
                        // A template like `{{ext}}` on an extensionless file renders
                        // empty; keep the original name rather than producing nothing.
                        input.name.to_owned()
                    } else {
                        rendered
                    }
                }
            };
            return Some(RuleMatch {
                rule_name: rule.name.clone(),
                priority: rule.priority,
                destination,
                file_name,
            });
        }
        None
    }

    /// Summaries in evaluation order.
    pub fn summaries(&self) -> Vec<RuleSummary> {
        self.rules
            .iter()
            .map(|rule| RuleSummary {
                name: rule.name.clone(),
                priority: rule.priority,
                description: rule.matchers.describe(),
                destination: rule.destination.source.clone(),
                filename: rule
                    .filename
                    .as_ref()
                    .map(|template| template.source.clone()),
            })
            .collect()
    }
}

// ── Raw TOML shape ──────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    #[serde(default)]
    rules: Vec<RawRule>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    name: String,
    #[serde(default)]
    priority: i32,
    r#match: RawMatch,
    destination: String,
    filename: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMatch {
    ext: Option<Vec<String>>,
    kind: Option<Vec<String>>,
    name_regex: Option<String>,
    name_glob: Option<String>,
    size_min: Option<SizeSpec>,
    size_max: Option<SizeSpec>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum SizeSpec {
    Bytes(u64),
    Text(String),
}

// ── Compiled rules ──────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
struct CompiledRule {
    name: String,
    priority: i32,
    matchers: Matchers,
    destination: Template,
    filename: Option<Template>,
}

#[derive(Debug, Clone)]
struct Matchers {
    exts: Option<Vec<String>>,
    kinds: Option<Vec<FileKind>>,
    name_contains: Option<Regex>,
    name_regex: Option<Regex>,
    name_glob: Option<(String, GlobMatcher)>,
    size_min: Option<u64>,
    size_max: Option<u64>,
}

impl RawMatch {
    fn into_matchers(self) -> Result<RuleMatchers, String> {
        let ext = match self.ext {
            Some(list) if list.is_empty() => {
                return Err("ext must list at least one extension".to_owned());
            }
            Some(list) => list,
            None => Vec::new(),
        };
        let kind = match self.kind {
            Some(list) if list.is_empty() => {
                return Err("kind must list at least one kind".to_owned());
            }
            Some(list) => {
                let mut kinds = Vec::new();
                for entry in list {
                    let token = entry.trim().to_ascii_lowercase();
                    let kind = FileKind::parse(&token).ok_or_else(|| {
                        format!(
                            "unknown kind `{entry}` (expected image, document, archive, installer, audio, video, code, or other)"
                        )
                    })?;
                    if !kinds.contains(&kind) {
                        kinds.push(kind);
                    }
                }
                kinds
            }
            None => Vec::new(),
        };
        let size_min = self.size_min.as_ref().map(parse_size).transpose()?;
        let size_max = self.size_max.as_ref().map(parse_size).transpose()?;
        normalized_matchers(&RuleMatchers {
            ext,
            kind,
            name_contains: None,
            name_regex: self.name_regex,
            name_glob: self.name_glob,
            size_min,
            size_max,
        })
    }
}

impl RuleMatchers {
    fn validate_and_normalize(&self) -> Result<Self, String> {
        normalized_matchers(self)
    }
}

fn normalized_matchers(raw: &RuleMatchers) -> Result<RuleMatchers, String> {
    let mut exts: Vec<String> = Vec::new();
    for entry in &raw.ext {
        let ext = entry.trim().trim_start_matches('.').to_ascii_lowercase();
        if ext.is_empty()
            || ext.contains('.')
            || ext.contains('/')
            || ext.contains('\\')
            || ext.chars().any(char::is_whitespace)
        {
            return Err(format!(
                "invalid extension `{entry}`: use a single extension such as \"pdf\""
            ));
        }
        if !exts.contains(&ext) {
            exts.push(ext);
        }
    }
    let mut kinds: Vec<FileKind> = Vec::new();
    for kind in &raw.kind {
        if !kinds.contains(kind) {
            kinds.push(*kind);
        }
    }
    let name_contains = raw
        .name_contains
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned);
    let name_regex = match raw.name_regex.as_deref() {
        Some("") => {
            return Err("name_regex cannot be empty".to_owned());
        }
        Some(pattern) => {
            Regex::new(pattern).map_err(|err| format!("invalid name_regex: {err}"))?;
            Some(pattern.to_owned())
        }
        None => None,
    };
    let name_glob = match raw.name_glob.as_deref() {
        Some(pattern) if pattern.trim().is_empty() => {
            return Err("name_glob cannot be empty".to_owned());
        }
        Some(pattern) => {
            GlobBuilder::new(pattern)
                .case_insensitive(true)
                .build()
                .map_err(|err| format!("invalid name_glob: {err}"))?;
            Some(pattern.to_owned())
        }
        None => None,
    };
    if let (Some(min), Some(max)) = (raw.size_min, raw.size_max)
        && min > max
    {
        return Err("size_min cannot be greater than size_max".to_owned());
    }
    let has_any = !exts.is_empty()
        || !kinds.is_empty()
        || name_contains.is_some()
        || name_regex.is_some()
        || name_glob.is_some()
        || raw.size_min.is_some()
        || raw.size_max.is_some();
    if !has_any {
        return Err(
            "match must set at least one of ext, kind, name_contains, name_regex, name_glob, size_min, or size_max"
                .to_owned(),
        );
    }
    Ok(RuleMatchers {
        ext: exts,
        kind: kinds,
        name_contains,
        name_regex,
        name_glob,
        size_min: raw.size_min,
        size_max: raw.size_max,
    })
}

fn validate_rule_name(name: &str) -> Result<String, String> {
    let name = name.trim().to_owned();
    if name.is_empty() {
        return Err("name cannot be empty".to_owned());
    }
    if name
        .chars()
        .any(|ch| ch == '/' || ch == '\\' || ch.is_control())
    {
        return Err("name cannot contain path separators or control characters".to_owned());
    }
    Ok(name)
}

fn compile_parts(
    name: String,
    matchers: RuleMatchers,
    destination: &str,
    filename: Option<String>,
    priority: i32,
) -> Result<CompiledRule, String> {
    let name = validate_rule_name(&name)?;
    let matchers = matchers.validate_and_normalize()?;
    let compiled_matchers = Matchers::from_normalized(matchers)?;
    let destination = Template::parse(destination, TemplateSlot::Destination)?;
    if !destination.starts_absolute() {
        return Err(
            "destination must be an absolute path or start with {{home}} (for example \"{{home}}/Documents\")"
                .to_owned(),
        );
    }
    let filename = match filename {
        Some(source) => {
            let template = Template::parse(&source, TemplateSlot::Filename)?;
            if template.is_effectively_empty() {
                return Err("filename cannot be empty".to_owned());
            }
            Some(template)
        }
        None => None,
    };
    Ok(CompiledRule {
        name,
        priority,
        matchers: compiled_matchers,
        destination,
        filename,
    })
}

/// Normalizes and validates an editable rule draft without requiring a home directory.
pub fn normalize_rule_draft(draft: RuleDraft) -> Result<RuleDraft, RuleSetError> {
    let name = validate_rule_name(&draft.name).map_err(RuleSetError)?;
    let matchers = draft
        .matchers
        .validate_and_normalize()
        .map_err(RuleSetError)?;
    let filename = draft
        .filename
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    compile_parts(
        name.clone(),
        matchers.clone(),
        &draft.destination,
        filename.clone(),
        0,
    )
    .map_err(RuleSetError)?;
    Ok(RuleDraft {
        name,
        enabled: draft.enabled,
        destination: draft.destination,
        filename,
        matchers,
    })
}

/// Normalizes and validates a draft including destination resolution against `home`.
pub fn validate_rule_draft(draft: RuleDraft, home: &Path) -> Result<RuleDraft, RuleSetError> {
    let normalized = normalize_rule_draft(draft)?;
    let rule = Rule {
        id: 0,
        name: normalized.name.clone(),
        enabled: true,
        destination: normalized.destination.clone(),
        filename: normalized.filename.clone(),
        matchers: normalized.matchers.clone(),
    };
    let rules = RuleSet::from_rules(&[rule])?;
    rules.validate_paths(home)?;
    Ok(normalized)
}

/// Imports rules from a legacy `rules.toml` document into ordered drafts. Priority and
/// declaration order become list order; template repeat collections are preserved.
pub fn import_rules_toml(source: &str) -> Result<Vec<RuleDraft>, RuleSetError> {
    let raw: RawFile = toml::from_str(source)
        .map_err(|err| RuleSetError(format!("rules.toml is not valid: {err}")))?;
    let mut drafts: Vec<(i32, RuleDraft)> = Vec::with_capacity(raw.rules.len());
    let mut names: HashSet<String> = HashSet::new();
    for (index, raw_rule) in raw.rules.into_iter().enumerate() {
        let display_name = raw_rule.name.trim().to_owned();
        let label = if display_name.is_empty() {
            format!("rule #{}", index + 1)
        } else {
            format!("rule #{} (`{display_name}`)", index + 1)
        };
        let priority = raw_rule.priority;
        let matchers = raw_rule
            .r#match
            .into_matchers()
            .map_err(|message| RuleSetError(format!("{label}: {message}")))?;
        let draft = normalize_rule_draft(RuleDraft {
            name: raw_rule.name,
            enabled: true,
            destination: raw_rule.destination,
            filename: raw_rule.filename,
            matchers,
        })
        .map_err(|err| RuleSetError(format!("{label}: {err}")))?;
        if !names.insert(draft.name.to_lowercase()) {
            return Err(RuleSetError(format!(
                "{label}: duplicate rule name `{}`",
                draft.name
            )));
        }
        drafts.push((priority, draft));
    }
    drafts.sort_by_key(|(priority, _)| std::cmp::Reverse(*priority));
    Ok(drafts.into_iter().map(|(_, draft)| draft).collect())
}

impl Matchers {
    fn from_normalized(raw: RuleMatchers) -> Result<Self, String> {
        let name_contains = match raw.name_contains {
            Some(text) => Some(
                RegexBuilder::new(&regex::escape(&text))
                    .case_insensitive(true)
                    .build()
                    .map_err(|err| format!("invalid name filter: {err}"))?,
            ),
            None => None,
        };
        let name_regex = raw
            .name_regex
            .map(|pattern| Regex::new(&pattern).map_err(|err| format!("invalid name_regex: {err}")))
            .transpose()?;
        let name_glob = raw
            .name_glob
            .map(|pattern| {
                let glob = GlobBuilder::new(&pattern)
                    .case_insensitive(true)
                    .build()
                    .map_err(|err| format!("invalid name_glob: {err}"))?;
                Ok::<_, String>((pattern, glob.compile_matcher()))
            })
            .transpose()?;
        Ok(Self {
            exts: (!raw.ext.is_empty()).then_some(raw.ext),
            kinds: (!raw.kind.is_empty()).then_some(raw.kind),
            name_contains,
            name_regex,
            name_glob,
            size_min: raw.size_min,
            size_max: raw.size_max,
        })
    }

    fn matches(&self, input: &RuleInput<'_>) -> bool {
        if let Some(exts) = &self.exts
            && !exts.iter().any(|ext| ext == input.ext)
        {
            return false;
        }
        if let Some(kinds) = &self.kinds
            && !kinds.contains(&input.kind)
        {
            return false;
        }
        if let Some(contains) = &self.name_contains
            && !contains.is_match(input.name)
        {
            return false;
        }
        if let Some(regex) = &self.name_regex
            && !regex.is_match(input.name)
        {
            return false;
        }
        if let Some((_, glob)) = &self.name_glob
            && !glob.is_match(input.name)
        {
            return false;
        }
        if let Some(min) = self.size_min
            && input.size_bytes < min
        {
            return false;
        }
        if let Some(max) = self.size_max
            && input.size_bytes > max
        {
            return false;
        }
        true
    }

    fn describe(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(exts) = &self.exts {
            parts.push(format!("extension: {}", exts.join(", ")));
        }
        if let Some(kinds) = &self.kinds {
            let labels: Vec<&str> = kinds.iter().map(|kind| kind.as_str()).collect();
            parts.push(format!("kind: {}", labels.join(", ")));
        }
        if let Some(contains) = &self.name_contains {
            parts.push(format!("name contains `{}`", contains.as_str()));
        }
        if let Some(regex) = &self.name_regex {
            parts.push(format!("name matches /{}/", regex.as_str()));
        }
        if let Some((pattern, _)) = &self.name_glob {
            parts.push(format!("name matches {pattern}"));
        }
        if let Some(min) = self.size_min {
            parts.push(format!("size ≥ {}", format_size(min)));
        }
        if let Some(max) = self.size_max {
            parts.push(format!("size ≤ {}", format_size(max)));
        }
        parts.join(" · ")
    }
}

fn parse_size(spec: &SizeSpec) -> Result<u64, String> {
    match spec {
        SizeSpec::Bytes(bytes) => Ok(*bytes),
        SizeSpec::Text(text) => parse_size_text(text),
    }
}

/// Parses a human-readable size such as `"500 KB"` or `"2 GB"` into bytes.
pub fn parse_size_text(text: &str) -> Result<u64, String> {
    const EXPECTED: &str =
        "expected a non-negative number with an optional unit (B, KB, MB, GB, TB)";
    let trimmed = text.trim();
    let number_end = trimmed
        .char_indices()
        .take_while(|(_, ch)| ch.is_ascii_digit() || *ch == '.')
        .map(|(index, ch)| index + ch.len_utf8())
        .last()
        .unwrap_or(0);
    let (number, unit) = trimmed.split_at(number_end);
    if number.is_empty() || number == "." {
        return Err(format!("invalid size `{text}`: {EXPECTED}"));
    }
    let value: f64 = number
        .parse()
        .map_err(|_| format!("invalid size `{text}`: {EXPECTED}"))?;
    let multiplier: u64 = match unit.trim().to_ascii_uppercase().as_str() {
        "" | "B" => 1,
        "KB" | "KIB" => 1 << 10,
        "MB" | "MIB" => 1 << 20,
        "GB" | "GIB" => 1 << 30,
        "TB" | "TIB" => 1 << 40,
        other => {
            return Err(format!(
                "unknown size unit `{other}` in `{text}` (use B, KB, MB, GB, or TB)"
            ));
        }
    };
    let bytes = value * multiplier as f64;
    if !bytes.is_finite() || bytes < 0.0 || bytes > u64::MAX as f64 {
        return Err(format!("size `{text}` is out of range"));
    }
    Ok(bytes.round() as u64)
}

/// Formats bytes using the same units accepted by [`parse_size_text`].
pub fn format_size(bytes: u64) -> String {
    const UNITS: [(&str, u64); 4] = [
        ("TB", 1 << 40),
        ("GB", 1 << 30),
        ("MB", 1 << 20),
        ("KB", 1 << 10),
    ];
    for (unit, size) in UNITS {
        if bytes >= size {
            let value = bytes as f64 / size as f64;
            if (value.fract()).abs() < 1e-9 {
                return format!("{} {unit}", value as u64);
            }
            return format!("{value:.1} {unit}");
        }
    }
    format!("{bytes} B")
}

// ── Templates ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
enum TemplateSlot {
    Destination,
    Filename,
}

impl TemplateSlot {
    fn allows(self, placeholder: Placeholder) -> bool {
        match self {
            Self::Destination => matches!(
                placeholder,
                Placeholder::Home | Placeholder::Year | Placeholder::Month | Placeholder::Day
            ),
            Self::Filename => !matches!(placeholder, Placeholder::Home),
        }
    }
}

impl fmt::Display for TemplateSlot {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Destination => formatter.write_str("destination"),
            Self::Filename => formatter.write_str("filename"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placeholder {
    Home,
    Year,
    Month,
    Day,
    Stem,
    Ext,
    Rule,
}

impl Placeholder {
    fn from_token(token: &str) -> Option<Self> {
        match token.to_ascii_lowercase().as_str() {
            "home" => Some(Self::Home),
            "year" => Some(Self::Year),
            "month" => Some(Self::Month),
            "day" => Some(Self::Day),
            "stem" => Some(Self::Stem),
            "ext" => Some(Self::Ext),
            "rule" => Some(Self::Rule),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
struct Template {
    /// The template text exactly as written in `rules.toml`.
    source: String,
    segments: Vec<Segment>,
}

#[derive(Debug, Clone)]
enum Segment {
    Literal(String),
    Placeholder(Placeholder),
}

struct PlaceholderValues<'a> {
    stem: &'a str,
    ext: &'a str,
    rule: &'a str,
}

impl Template {
    fn parse(source: &str, slot: TemplateSlot) -> Result<Self, String> {
        let mut segments: Vec<Segment> = Vec::new();
        let mut literal = String::new();
        let mut rest = source;

        while let Some(start) = rest.find("{{") {
            literal.push_str(&rest[..start]);
            let after_open = &rest[start + 2..];
            let Some(end) = after_open.find("}}") else {
                return Err(format!("unclosed `{{{{` in {slot} template `{source}`"));
            };
            let token = after_open[..end].trim();
            if token.contains("{{") {
                return Err(format!("nested `{{{{` in {slot} template `{source}`"));
            }
            let placeholder = Placeholder::from_token(token)
                .ok_or_else(|| format!("unknown placeholder `{{{{{token}}}}}` in {slot}"))?;
            if !slot.allows(placeholder) {
                return Err(format!(
                    "placeholder `{{{{{token}}}}}` is not allowed in {slot}"
                ));
            }
            if !literal.is_empty() {
                check_literal(&literal, slot)?;
                segments.push(Segment::Literal(std::mem::take(&mut literal)));
            }
            segments.push(Segment::Placeholder(placeholder));
            rest = &after_open[end + 2..];
        }
        if rest.contains("}}") {
            return Err(format!("unmatched `}}}}` in {slot} template `{source}`"));
        }
        literal.push_str(rest);
        if !literal.is_empty() {
            check_literal(&literal, slot)?;
            segments.push(Segment::Literal(literal));
        }

        Ok(Self {
            source: source.to_owned(),
            segments,
        })
    }

    fn starts_absolute(&self) -> bool {
        match self.segments.first() {
            Some(Segment::Placeholder(Placeholder::Home)) => true,
            Some(Segment::Literal(text)) => {
                let bytes = text.as_bytes();
                bytes
                    .first()
                    .is_some_and(|first| *first == b'/' || *first == b'\\')
                    || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
            }
            _ => false,
        }
    }

    fn is_effectively_empty(&self) -> bool {
        self.segments.iter().all(|segment| match segment {
            Segment::Literal(text) => text.trim().is_empty(),
            Segment::Placeholder(_) => false,
        })
    }

    fn render(&self, context: &TemplateContext<'_>, values: &PlaceholderValues<'_>) -> String {
        let mut out = String::new();
        for segment in &self.segments {
            match segment {
                Segment::Literal(text) => out.push_str(text),
                Segment::Placeholder(placeholder) => match placeholder {
                    Placeholder::Home => out.push_str(&context.home.to_string_lossy()),
                    Placeholder::Year => out.push_str(&format!("{:04}", context.year)),
                    Placeholder::Month => out.push_str(&format!("{:02}", context.month)),
                    Placeholder::Day => out.push_str(&format!("{:02}", context.day)),
                    Placeholder::Stem => out.push_str(values.stem),
                    Placeholder::Ext => out.push_str(values.ext),
                    Placeholder::Rule => out.push_str(values.rule),
                },
            }
        }
        out
    }
}

fn check_literal(text: &str, slot: TemplateSlot) -> Result<(), String> {
    if matches!(slot, TemplateSlot::Filename)
        && (text.contains('/') || text.contains('\\') || text.contains('\0'))
    {
        return Err("filename cannot contain path separators".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(home: &Path) -> TemplateContext<'_> {
        TemplateContext {
            home,
            year: 2026,
            month: 12,
            day: 21,
        }
    }

    fn input<'a>(name: &'a str, ext: &'a str, kind: FileKind, size_bytes: u64) -> RuleInput<'a> {
        RuleInput {
            name,
            ext,
            kind,
            size_bytes,
        }
    }

    fn rules_with_absolute_destination() -> String {
        let home = std::env::temp_dir().to_string_lossy().replace('\\', "/");
        r#"
[[rules]]
name = "First low"
priority = 10
match = { ext = ["pdf"] }
destination = "__HOME__/Filed/Low"

[[rules]]
name = "Winner"
priority = 100
match = { ext = ["pdf"], name_regex = "(?i)invoice|receipt" }
destination = "__HOME__/Filed/{{year}}/{{month}}/{{day}}"
filename = "{{stem}} - {{rule}}.{{ext}}"

[[rules]]
name = "Tie loser"
priority = 100
match = { ext = ["pdf"], kind = ["document"] }
destination = "__HOME__/Filed/Other"
"#
        .replace("__HOME__", &home)
    }

    #[test]
    fn higher_priority_wins_and_ties_keep_declaration_order() {
        let rules = RuleSet::parse(&rules_with_absolute_destination()).unwrap();
        let home = std::env::temp_dir();
        let ctx = context(&home);

        let winner = rules
            .evaluate(
                &input("Q3 Invoice.pdf", "pdf", FileKind::Document, 100),
                &ctx,
            )
            .unwrap();
        assert_eq!(winner.rule_name, "Winner");
        assert_eq!(winner.priority, 100);
        assert_eq!(winner.file_name, "Q3 Invoice - Winner.pdf");
        assert!(winner.destination.ends_with("/Filed/2026/12/21"));

        // Both 100-priority rules match this receipt PDF; the earlier one must win.
        let tie = rules
            .evaluate(
                &input("Receipt notes.pdf", "pdf", FileKind::Document, 100),
                &ctx,
            )
            .unwrap();
        assert_eq!(tie.rule_name, "Winner");
        assert_eq!(tie.file_name, "Receipt notes - Winner.pdf");

        // A non-PDF matches nothing.
        assert!(
            rules
                .evaluate(&input("photo.png", "png", FileKind::Image, 10), &ctx)
                .is_none()
        );
    }

    #[test]
    fn summaries_follow_evaluation_order_and_describe_matchers() {
        let rules = RuleSet::parse(&rules_with_absolute_destination()).unwrap();
        let summaries = rules.summaries();
        let names: Vec<&str> = summaries.iter().map(|rule| rule.name.as_str()).collect();
        assert_eq!(names, ["Winner", "Tie loser", "First low"]);
        assert_eq!(
            summaries[0].description,
            "extension: pdf · name matches /(?i)invoice|receipt/"
        );
        assert!(
            summaries[0]
                .destination
                .ends_with("/Filed/{{year}}/{{month}}/{{day}}")
        );
        assert_eq!(
            summaries[0].filename.as_deref(),
            Some("{{stem}} - {{rule}}.{{ext}}")
        );
        assert_eq!(summaries[2].filename, None);
        assert_eq!(summaries[1].description, "extension: pdf · kind: document");
    }

    #[test]
    fn supports_every_matcher_individually_and_together() {
        let rules = RuleSet::parse(
            r#"
[[rules]]
name = "Glob"
match = { name_glob = "Screen*shot*" }
destination = "/Filed/Glob"

[[rules]]
name = "Kinds"
match = { kind = ["image", "video"] }
destination = "/Filed/Kinds"

[[rules]]
name = "Sizes"
match = { size_min = "1 KB", size_max = "2 MB" }
destination = "/Filed/Sizes"

[[rules]]
name = "All"
priority = 5
match = { ext = [".PNG"], name_regex = "^IMG_\\d+", kind = ["image"], size_min = 100, size_max = 1000 }
destination = "/Filed/All"
filename = "{{stem}}_{{year}}{{month}}{{day}}.{{ext}}"
"#,
        )
        .unwrap();
        let ctx = context(Path::new("/home/me"));

        // Glob is case-insensitive over the whole file name.
        assert_eq!(
            rules
                .evaluate(
                    &input("screenshot 2026.png", "png", FileKind::Image, 5),
                    &ctx
                )
                .unwrap()
                .rule_name,
            "Glob"
        );
        // Kind list.
        assert_eq!(
            rules
                .evaluate(&input("clip.mp4", "mp4", FileKind::Video, 5), &ctx)
                .unwrap()
                .rule_name,
            "Kinds"
        );
        // Size range is inclusive; 1 KB = 1024 bytes, 2 MB = 2 * 1024 * 1024.
        assert_eq!(
            rules
                .evaluate(&input("data.bin", "bin", FileKind::Other, 1024), &ctx)
                .unwrap()
                .rule_name,
            "Sizes"
        );
        assert_eq!(
            rules
                .evaluate(
                    &input("data.bin", "bin", FileKind::Other, 2 * 1024 * 1024),
                    &ctx
                )
                .unwrap()
                .rule_name,
            "Sizes"
        );
        assert!(
            rules
                .evaluate(&input("tiny.bin", "bin", FileKind::Other, 1023), &ctx)
                .is_none()
        );
        // All matchers combine with AND; ext matches case-insensitively and ignores a leading dot.
        let matched = rules
            .evaluate(&input("IMG_0042.PNG", "png", FileKind::Image, 500), &ctx)
            .unwrap();
        assert_eq!(matched.rule_name, "All");
        assert_eq!(matched.file_name, "IMG_0042_20261221.png");
        // One matcher failing means the "All" rule is skipped; the image falls through to
        // the next matching rule instead.
        let fallback = rules
            .evaluate(&input("IMG_0042.PNG", "png", FileKind::Image, 1001), &ctx)
            .unwrap();
        assert_eq!(fallback.rule_name, "Kinds");
    }

    #[test]
    fn renders_templates_and_falls_back_to_the_original_name() {
        let rules = RuleSet::parse(
            r#"
[[rules]]
name = "Renamed"
priority = 10
match = { ext = ["pdf"] }
destination = "{{home}}/Docs/{{year}}-{{month}}-{{day}}"
filename = "{{stem}} - {{rule}}.{{ext}}"

[[rules]]
name = "Empty render"
priority = 5
match = { size_min = "1 MB" }
destination = "{{home}}/Docs/Other"
filename = "{{ext}}"
"#,
        )
        .unwrap();
        let ctx = context(Path::new("/home/me"));

        let renamed = rules
            .evaluate(
                &input("archive.tar.pdf", "pdf", FileKind::Document, 1),
                &ctx,
            )
            .unwrap();
        assert_eq!(renamed.destination, "/home/me/Docs/2026-12-21");
        assert_eq!(renamed.file_name, "archive.tar - Renamed.pdf");

        // `{{ext}}` renders empty for an extensionless file, so the original name is kept.
        let fallback = rules
            .evaluate(
                &input("README", "", FileKind::Document, 2 * 1024 * 1024),
                &ctx,
            )
            .unwrap();
        assert_eq!(fallback.rule_name, "Empty render");
        assert_eq!(fallback.destination, "/home/me/Docs/Other");
        assert_eq!(fallback.file_name, "README");
    }

    #[test]
    fn missing_filename_keeps_the_original_name() {
        let rules = RuleSet::parse(
            r#"
[[rules]]
name = "Keep"
match = { ext = ["txt"] }
destination = "{{home}}/Filed"
"#,
        )
        .unwrap();
        let ctx = context(Path::new("/home/me"));
        let matched = rules
            .evaluate(&input("Notes.TXT", "txt", FileKind::Document, 3), &ctx)
            .unwrap();
        assert_eq!(matched.file_name, "Notes.TXT");
    }

    #[test]
    fn empty_document_is_a_valid_empty_set() {
        let rules = RuleSet::parse("").unwrap();
        assert!(rules.is_empty());
        assert_eq!(rules.len(), 0);
        assert!(
            rules
                .evaluate(
                    &input("a.pdf", "pdf", FileKind::Document, 1),
                    &context(Path::new("/h"))
                )
                .is_none()
        );
    }

    #[test]
    fn validates_destinations_against_the_platform() {
        let home = std::env::temp_dir();
        let rules = RuleSet::parse(&rules_with_absolute_destination()).unwrap();
        rules.validate_paths(&home).unwrap();

        // Home-relative templates validate everywhere because home is absolute.
        let relative_to_home = "[[rules]]\nname = \"Home\"\nmatch = { ext = [\"txt\"] }\ndestination = \"{{home}}/Docs\"\n";
        RuleSet::parse(relative_to_home)
            .unwrap()
            .validate_paths(&home)
            .unwrap();
    }

    #[test]
    fn reports_helpful_validation_errors() {
        let cases: [(&str, &str); 12] = [
            (
                "[[rules]]\nname = \"Bad regex\"\nmatch = { name_regex = \"(\" }\ndestination = \"/x\"\n",
                "invalid name_regex",
            ),
            (
                "[[rules]]\nname = \"Typo\"\nmatch = { ext = [\"pdf\"] }\ndestinaton = \"/x\"\n",
                "unknown field `destinaton`",
            ),
            (
                "[[rule]]\nname = \"Wrong table\"\nmatch = { ext = [\"pdf\"] }\ndestination = \"/x\"\n",
                "unknown field `rule`",
            ),
            (
                "[[rules]]\nname = \"Relative\"\nmatch = { ext = [\"pdf\"] }\ndestination = \"Documents/Finance\"\n",
                "destination must be an absolute path",
            ),
            (
                "[[rules]]\nname = \"Empty match\"\nmatch = {}\ndestination = \"/x\"\n",
                "match must set at least one",
            ),
            (
                "[[rules]]\nname = \"Bad kind\"\nmatch = { kind = [\"spreadsheet\"] }\ndestination = \"/x\"\n",
                "unknown kind `spreadsheet`",
            ),
            (
                "[[rules]]\nname = \"Bad ext\"\nmatch = { ext = [\"tar.gz\"] }\ndestination = \"/x\"\n",
                "invalid extension `tar.gz`",
            ),
            (
                "[[rules]]\nname = \"Bad glob\"\nmatch = { name_glob = \"[\" }\ndestination = \"/x\"\n",
                "invalid name_glob",
            ),
            (
                "[[rules]]\nname = \"Bad size\"\nmatch = { size_max = \"5 XB\" }\ndestination = \"/x\"\n",
                "unknown size unit `XB`",
            ),
            (
                "[[rules]]\nname = \"Backwards\"\nmatch = { size_min = \"2 MB\", size_max = \"1 MB\" }\ndestination = \"/x\"\n",
                "size_min cannot be greater than size_max",
            ),
            (
                "[[rules]]\nname = \"Bad placeholder\"\nmatch = { ext = [\"pdf\"] }\ndestination = \"{{home}}/{{colour}}\"\n",
                "unknown placeholder `{{colour}}`",
            ),
            (
                "[[rules]]\nname = \"Slash\"\nmatch = { ext = [\"pdf\"] }\ndestination = \"/x\"\nfilename = \"a/b.pdf\"\n",
                "filename cannot contain path separators",
            ),
        ];
        for (source, expected) in cases {
            let error = RuleSet::parse(source).unwrap_err().to_string();
            assert!(
                error.contains(expected),
                "expected `{expected}` in `{error}`"
            );
        }

        let duplicate = "[[rules]]\nname = \"Same\"\nmatch = { ext = [\"pdf\"] }\ndestination = \"/x\"\n[[rules]]\nname = \"same\"\nmatch = { ext = [\"txt\"] }\ndestination = \"/y\"\n";
        let error = RuleSet::parse(duplicate).unwrap_err().to_string();
        assert!(error.contains("duplicate rule name `same`"), "{error}");

        let home_in_name = "[[rules]]\nname = \"Home\"\nmatch = { ext = [\"pdf\"] }\ndestination = \"/x\"\nfilename = \"{{home}}.pdf\"\n";
        let error = RuleSet::parse(home_in_name).unwrap_err().to_string();
        assert!(error.contains("not allowed in filename"), "{error}");
    }

    fn rule(id: i64, name: &str, enabled: bool, destination: &str, matchers: RuleMatchers) -> Rule {
        Rule {
            id,
            name: name.to_owned(),
            enabled,
            destination: destination.to_owned(),
            filename: None,
            matchers,
        }
    }

    #[test]
    fn from_rules_preserves_stored_order_and_skips_disabled() {
        let rules = vec![
            rule(
                1,
                "First",
                true,
                "/tmp/first",
                RuleMatchers {
                    ext: vec!["pdf".to_owned()],
                    ..RuleMatchers::default()
                },
            ),
            rule(
                2,
                "Paused",
                false,
                "relative-is-ignored",
                RuleMatchers {
                    ext: vec!["pdf".to_owned()],
                    ..RuleMatchers::default()
                },
            ),
            rule(
                3,
                "Second",
                true,
                "/tmp/second",
                RuleMatchers {
                    ext: vec!["pdf".to_owned()],
                    ..RuleMatchers::default()
                },
            ),
        ];
        let set = RuleSet::from_rules(&rules).unwrap();
        assert_eq!(set.len(), 2);
        let ctx = context(Path::new("/home/me"));
        let matched = set
            .evaluate(&input("report.pdf", "pdf", FileKind::Document, 10), &ctx)
            .unwrap();
        assert_eq!(matched.rule_name, "First");
        assert_eq!(matched.destination, "/tmp/first");

        let mut reordered = rules;
        reordered.swap(0, 2);
        let set = RuleSet::from_rules(&reordered).unwrap();
        let matched = set
            .evaluate(&input("report.pdf", "pdf", FileKind::Document, 10), &ctx)
            .unwrap();
        assert_eq!(matched.rule_name, "Second");
    }

    #[test]
    fn name_contains_is_literal_and_case_insensitive() {
        let rule = rule(
            1,
            "Contains",
            true,
            "/tmp/contains",
            RuleMatchers {
                name_contains: Some("v1.2".to_owned()),
                ..RuleMatchers::default()
            },
        );
        let set = RuleSet::from_rules(&[rule]).unwrap();
        let ctx = context(Path::new("/home/me"));
        assert!(
            set.evaluate(
                &input("Report V1.2 final.pdf", "pdf", FileKind::Document, 10),
                &ctx
            )
            .is_some()
        );
        assert!(
            set.evaluate(
                &input("Report V1x2 final.pdf", "pdf", FileKind::Document, 10),
                &ctx
            )
            .is_none()
        );
    }

    #[test]
    fn normalize_and_validate_rule_drafts() {
        let home = std::env::temp_dir();
        let draft = RuleDraft {
            name: "  Notes  ".to_owned(),
            enabled: false,
            destination: "{{home}}/Notes".to_owned(),
            filename: Some("  ".to_owned()),
            matchers: RuleMatchers {
                ext: vec![" .TXT ".to_owned(), "txt".to_owned()],
                name_contains: Some("  invoice  ".to_owned()),
                ..RuleMatchers::default()
            },
        };
        let normalized = validate_rule_draft(draft, &home).unwrap();
        assert_eq!(normalized.name, "Notes");
        assert!(!normalized.enabled);
        assert_eq!(normalized.filename, None);
        assert_eq!(normalized.matchers.ext, ["txt"]);
        assert_eq!(
            normalized.matchers.name_contains.as_deref(),
            Some("invoice")
        );

        let valid = || RuleDraft {
            name: "Rule".to_owned(),
            enabled: true,
            destination: "/tmp/out".to_owned(),
            filename: None,
            matchers: RuleMatchers {
                ext: vec!["txt".to_owned()],
                ..RuleMatchers::default()
            },
        };
        let mut empty_name = valid();
        empty_name.name = "  ".to_owned();
        assert!(
            normalize_rule_draft(empty_name)
                .unwrap_err()
                .to_string()
                .contains("name cannot be empty")
        );

        let mut empty_match = valid();
        empty_match.matchers.ext.clear();
        assert!(
            normalize_rule_draft(empty_match)
                .unwrap_err()
                .to_string()
                .contains("match must set at least one")
        );

        let mut bad_regex = valid();
        bad_regex.matchers.name_regex = Some("(".to_owned());
        assert!(
            normalize_rule_draft(bad_regex)
                .unwrap_err()
                .to_string()
                .contains("invalid name_regex")
        );

        let mut bad_range = valid();
        bad_range.matchers.size_min = Some(100);
        bad_range.matchers.size_max = Some(10);
        assert!(
            normalize_rule_draft(bad_range)
                .unwrap_err()
                .to_string()
                .contains("size_min cannot be greater than size_max")
        );

        let mut relative = valid();
        relative.destination = "relative/folder".to_owned();
        assert!(
            normalize_rule_draft(relative)
                .unwrap_err()
                .to_string()
                .contains("destination must be an absolute path")
        );
    }

    #[test]
    fn import_rules_toml_orders_by_priority_and_preserves_templates() {
        let source = r#"
[[rules]]
name = "Low"
priority = 10
match = { ext = ["txt"] }
destination = "{{home}}/Low"

[[rules]]
name = "High"
priority = 50
match = { ext = ["pdf"], size_min = "10 KB" }
destination = "{{home}}/High/{{year}}"
filename = "{{stem}}-{{rule}}.{{ext}}"

[[rules]]
name = "Tie"
priority = 50
match = { kind = ["image"] }
destination = "/tmp/Tie"
"#;
        let drafts = import_rules_toml(source).unwrap();
        let names: Vec<&str> = drafts.iter().map(|draft| draft.name.as_str()).collect();
        assert_eq!(names, ["High", "Tie", "Low"]);
        assert!(drafts.iter().all(|draft| draft.enabled));
        assert_eq!(drafts[0].destination, "{{home}}/High/{{year}}");
        assert_eq!(
            drafts[0].filename.as_deref(),
            Some("{{stem}}-{{rule}}.{{ext}}")
        );
        assert_eq!(drafts[0].matchers.ext, ["pdf"]);
        assert_eq!(drafts[0].matchers.size_min, Some(10 * 1024));
        assert_eq!(drafts[1].matchers.kind, [FileKind::Image]);

        let duplicate = "[[rules]]\nname = \"Same\"\nmatch = { ext = [\"pdf\"] }\ndestination = \"/tmp/x\"\n[[rules]]\nname = \"same\"\nmatch = { ext = [\"txt\"] }\ndestination = \"/tmp/y\"\n";
        let error = import_rules_toml(duplicate).unwrap_err().to_string();
        assert!(error.contains("duplicate rule name"), "{error}");

        let invalid = "[[rules]]\nname = \"Broken\"\nmatch = { name_regex = \"(\" }\ndestination = \"/tmp/x\"\n";
        let error = import_rules_toml(invalid).unwrap_err().to_string();
        assert!(error.contains("invalid name_regex"), "{error}");
    }
}
