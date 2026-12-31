//! memory.rs — Lightweight persistent local memory stored at
//! %APPDATA%\DesktopBuddy\memory.json.
//!
//! Learns non-sensitive preferences gradually with deduplication and bounded
//! confidence. Blocks passwords, API keys, tokens, and secrets from ever being
//! saved. Uses a tiny zero-dependency JSON serializer/parser to keep the binary
//! compact and fast.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::path::PathBuf;

use crate::personality::RelationshipState;

const MAX_PREFERENCES: usize = 32;
const MAX_RECENT_AI_LINES: usize = 12;

#[derive(Clone, Debug, PartialEq)]
pub struct MemorySettings {
    pub gemini_enabled: bool,
    pub ai_dialogue_enabled: bool,
    pub ai_activity_enabled: bool,
    pub memory_enabled: bool,
    pub taste_learning_enabled: bool,
    pub physical_reactions_enabled: bool,
    pub playful_revenge_enabled: bool,
    pub relationship_enabled: bool,
    pub inactivity_awareness_enabled: bool,
    pub content_understanding_enabled: bool,
    pub curiosity_mode_enabled: bool,
    pub auto_update_checks: bool,
    pub update_channel: String,
    pub inactivity_short_secs: u32,
    pub inactivity_sleep_secs: u32,
    pub inactivity_extended_secs: u32,
}

impl Default for MemorySettings {
    fn default() -> Self {
        Self {
            gemini_enabled: true,
            ai_dialogue_enabled: true,
            ai_activity_enabled: false,
            memory_enabled: true,
            taste_learning_enabled: true,
            physical_reactions_enabled: true,
            playful_revenge_enabled: true,
            relationship_enabled: true,
            inactivity_awareness_enabled: true,
            content_understanding_enabled: false, // Privacy: strictly opt-in!
            curiosity_mode_enabled: false,        // Opt-in: disabled until enabled by user
            auto_update_checks: true,
            update_channel: "stable".into(),
            inactivity_short_secs: 120,
            inactivity_sleep_secs: 300,
            inactivity_extended_secs: 600,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preference {
    pub key: String,
    pub value: String,
    pub category: String,
    pub confidence: f32,
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LocalMemory {
    pub settings: MemorySettings,
    pub relationship: RelationshipState,
    pub activity_counts: BTreeMap<String, u32>,
    pub preferences: Vec<Preference>,
    pub recent_ai_lines: VecDeque<String>,
    pending_tastes: HashMap<String, u32>,
    path: PathBuf,
}

pub fn default_memory_path() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        PathBuf::from(appdata).join("DesktopBuddy").join("memory.json")
    } else {
        PathBuf::from("memory.json")
    }
}

/// Rejects strings that look like API keys, passwords, tokens, or secrets.
pub fn is_sensitive_text(text: &str) -> bool {
    let lower = text.to_lowercase();
    const BLOCKED: &[&str] = &[
        "password",
        "passwd",
        "api_key",
        "apikey",
        "secret",
        "bearer ",
        "authorization",
        "aiza",
        "aq.ab",
        "sk-",
        "ghp_",
        "access_token",
        "private_key",
        "credit card",
        "cvv",
        "ssn",
    ];
    BLOCKED.iter().any(|pat| lower.contains(pat))
}

pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

pub fn json_unescape_at(s: &str, start: usize) -> Option<(String, usize)> {
    let bytes = s.as_bytes();
    if bytes.get(start)? != &b'"' {
        return None;
    }
    let mut out = String::new();
    let mut i = start + 1;
    while i < bytes.len() {
        let ch = s[i..].chars().next()?;
        i += ch.len_utf8();
        match ch {
            '"' => return Some((out, i)),
            '\\' => {
                let esc = s[i..].chars().next()?;
                i += esc.len_utf8();
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'b' => out.push('\u{0008}'),
                    'f' => out.push('\u{000C}'),
                    'u' => {
                        if i + 4 > s.len() {
                            return None;
                        }
                        let hex = &s[i..i + 4];
                        let code = u16::from_str_radix(hex, 16).ok()?;
                        i += 4;
                        if (0xD800..=0xDBFF).contains(&code) && i + 6 <= s.len() && &s[i..i + 2] == "\\u" {
                            let low = u16::from_str_radix(&s[i + 2..i + 6], 16).ok()?;
                            if (0xDC00..=0xDFFF).contains(&low) {
                                let cp = 0x10000
                                    + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                                if let Some(c) = char::from_u32(cp) {
                                    out.push(c);
                                }
                                i += 6;
                            }
                        } else if let Some(c) = char::from_u32(code as u32) {
                            out.push(c);
                        }
                    }
                    other => out.push(other),
                }
            }
            c => out.push(c),
        }
    }
    None
}

fn find_key_value<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\"");
    let mut pos = 0;
    while let Some(idx) = json[pos..].find(&needle) {
        let after = pos + idx + needle.len();
        let rest = json[after..].trim_start();
        if let Some(val) = rest.strip_prefix(':') {
            return Some(val.trim_start());
        }
        pos = after;
    }
    None
}

fn parse_bool(json: &str, key: &str, default: bool) -> bool {
    match find_key_value(json, key) {
        Some(v) if v.starts_with("true") => true,
        Some(v) if v.starts_with("false") => false,
        _ => default,
    }
}

fn parse_u32(json: &str, key: &str, default: u32) -> u32 {
    if let Some(v) = find_key_value(json, key) {
        let digits: String = v.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse::<u32>() {
            return n;
        }
    }
    default
}

fn parse_f32(json: &str, key: &str, default: f32) -> f32 {
    if let Some(v) = find_key_value(json, key) {
        let num: String = v
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
            .collect();
        if let Ok(n) = num.parse::<f32>() {
            return n;
        }
    }
    default
}

fn parse_string(json: &str, key: &str) -> Option<String> {
    let v = find_key_value(json, key)?;
    json_unescape_at(v, 0).map(|(s, _)| s)
}

fn parse_string_array(json: &str, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(v) = find_key_value(json, key) else {
        return out;
    };
    let Some(mut rest) = v.strip_prefix('[') else {
        return out;
    };
    loop {
        rest = rest.trim_start();
        if rest.starts_with(']') || rest.is_empty() {
            break;
        }
        if let Some((s, end)) = json_unescape_at(rest, 0) {
            out.push(s);
            rest = rest[end..].trim_start();
            if let Some(r) = rest.strip_prefix(',') {
                rest = r;
            }
        } else {
            break;
        }
    }
    out
}

fn parse_activity_counts(json: &str) -> BTreeMap<String, u32> {
    let mut map = BTreeMap::new();
    let Some(v) = find_key_value(json, "activity_counts") else {
        return map;
    };
    let Some(start) = v.strip_prefix('{') else {
        return map;
    };
    let Some(end_idx) = start.find('}') else {
        return map;
    };
    let body = &start[..end_idx];
    for pair in body.split(',') {
        let pair = pair.trim();
        if pair.is_empty() {
            continue;
        }
        if let Some((k, next)) = json_unescape_at(pair, 0) {
            let val_s = pair[next..].trim_start().strip_prefix(':').unwrap_or("").trim();
            if let Ok(n) = val_s.parse::<u32>() {
                map.insert(k, n);
            }
        }
    }
    map
}

fn parse_preferences(json: &str) -> Vec<Preference> {
    let mut out = Vec::new();
    let Some(v) = find_key_value(json, "preferences") else {
        return out;
    };
    let Some(mut rest) = v.strip_prefix('[') else {
        return out;
    };
    while let Some(obj_start) = rest.find('{') {
        let Some(bracket) = rest.find(']') else {
            break;
        };
        if obj_start > bracket {
            break;
        }
        let after = &rest[obj_start..];
        let Some(obj_end) = after.find('}') else {
            break;
        };
        let obj = &after[..=obj_end];
        if let (Some(key), Some(value)) = (parse_string(obj, "key"), parse_string(obj, "value")) {
            let category = parse_string(obj, "category").unwrap_or_else(|| "general".into());
            let confidence = parse_f32(obj, "confidence", 0.5).clamp(0.1, 1.0);
            let count = parse_u32(obj, "count", 1).max(1);
            if !is_sensitive_text(&key) && !is_sensitive_text(&value) {
                out.push(Preference {
                    key,
                    value,
                    category,
                    confidence,
                    count,
                });
            }
        }
        rest = &after[obj_end + 1..];
    }
    out
}

impl LocalMemory {
    pub fn load_default() -> Self {
        Self::load_from(default_memory_path())
    }

    pub fn load_from(path: PathBuf) -> Self {
        let mut mem = Self {
            settings: MemorySettings::default(),
            relationship: RelationshipState::default(),
            activity_counts: BTreeMap::new(),
            preferences: Vec::new(),
            recent_ai_lines: VecDeque::with_capacity(MAX_RECENT_AI_LINES),
            pending_tastes: HashMap::new(),
            path,
        };
        if let Ok(raw) = fs::read_to_string(&mem.path) {
            mem.settings.gemini_enabled = parse_bool(&raw, "gemini_enabled", true);
            mem.settings.ai_dialogue_enabled = parse_bool(&raw, "ai_dialogue_enabled", true);
            mem.settings.ai_activity_enabled = parse_bool(&raw, "ai_activity_enabled", false);
            mem.settings.memory_enabled = parse_bool(&raw, "memory_enabled", true);
            mem.settings.taste_learning_enabled = parse_bool(&raw, "taste_learning_enabled", true);
            mem.settings.physical_reactions_enabled = parse_bool(&raw, "physical_reactions_enabled", true);
            mem.settings.playful_revenge_enabled = parse_bool(&raw, "playful_revenge_enabled", true);
            mem.settings.relationship_enabled = parse_bool(&raw, "relationship_enabled", true);
            mem.settings.inactivity_awareness_enabled = parse_bool(&raw, "inactivity_awareness_enabled", true);
            mem.settings.content_understanding_enabled = parse_bool(&raw, "content_understanding_enabled", false);
            mem.settings.curiosity_mode_enabled = parse_bool(&raw, "curiosity_mode_enabled", false);
            mem.settings.auto_update_checks = parse_bool(&raw, "auto_update_checks", true);
            if let Some(ch) = parse_string(&raw, "update_channel") {
                mem.settings.update_channel = if ch.eq_ignore_ascii_case("beta") {
                    "beta".into()
                } else {
                    "stable".into()
                };
            }
            mem.settings.inactivity_short_secs = parse_u32(&raw, "inactivity_short_secs", 120).max(15);
            mem.settings.inactivity_sleep_secs = parse_u32(&raw, "inactivity_sleep_secs", 300).max(30);
            mem.settings.inactivity_extended_secs = parse_u32(&raw, "inactivity_extended_secs", 600).max(60);

            mem.relationship.familiarity = parse_f32(&raw, "rel_familiarity", 12.0).clamp(0.0, 100.0);
            mem.relationship.trust = parse_f32(&raw, "rel_trust", 45.0).clamp(0.0, 100.0);
            mem.relationship.playfulness = parse_f32(&raw, "rel_playfulness", 35.0).clamp(0.0, 100.0);
            mem.relationship.frustration = parse_f32(&raw, "rel_frustration", 0.0).clamp(0.0, 100.0);
            mem.relationship.curiosity = parse_f32(&raw, "rel_curiosity", 40.0).clamp(0.0, 100.0);
            mem.relationship.routine_familiarity = parse_f32(&raw, "rel_routine_familiarity", 10.0).clamp(0.0, 100.0);

            mem.activity_counts = parse_activity_counts(&raw);
            mem.preferences = parse_preferences(&raw);
            for line in parse_string_array(&raw, "recent_ai_lines") {
                if !is_sensitive_text(&line) {
                    mem.recent_ai_lines.push_back(line);
                }
            }
            while mem.recent_ai_lines.len() > MAX_RECENT_AI_LINES {
                mem.recent_ai_lines.pop_front();
            }
        }
        mem
    }

    pub fn path(&self) -> &PathBuf {
        &self.path
    }

    pub fn to_json(&self) -> String {
        let mut out = String::from("{\n");
        out.push_str("  \"settings\": {\n");
        out.push_str(&format!(
            "    \"gemini_enabled\": {},\n    \"ai_dialogue_enabled\": {},\n    \"ai_activity_enabled\": {},\n    \"memory_enabled\": {},\n    \"taste_learning_enabled\": {},\n    \"physical_reactions_enabled\": {},\n    \"playful_revenge_enabled\": {},\n    \"relationship_enabled\": {},\n    \"inactivity_awareness_enabled\": {},\n    \"content_understanding_enabled\": {},\n    \"curiosity_mode_enabled\": {},\n    \"auto_update_checks\": {},\n    \"update_channel\": \"{}\",\n    \"inactivity_short_secs\": {},\n    \"inactivity_sleep_secs\": {},\n    \"inactivity_extended_secs\": {}\n",
            self.settings.gemini_enabled,
            self.settings.ai_dialogue_enabled,
            self.settings.ai_activity_enabled,
            self.settings.memory_enabled,
            self.settings.taste_learning_enabled,
            self.settings.physical_reactions_enabled,
            self.settings.playful_revenge_enabled,
            self.settings.relationship_enabled,
            self.settings.inactivity_awareness_enabled,
            self.settings.content_understanding_enabled,
            self.settings.curiosity_mode_enabled,
            self.settings.auto_update_checks,
            json_escape(&self.settings.update_channel),
            self.settings.inactivity_short_secs,
            self.settings.inactivity_sleep_secs,
            self.settings.inactivity_extended_secs
        ));
        out.push_str("  },\n");

        out.push_str("  \"relationship\": {\n");
        out.push_str(&format!(
            "    \"rel_familiarity\": {:.2},\n    \"rel_trust\": {:.2},\n    \"rel_playfulness\": {:.2},\n    \"rel_frustration\": {:.2},\n    \"rel_curiosity\": {:.2},\n    \"rel_routine_familiarity\": {:.2}\n",
            self.relationship.familiarity,
            self.relationship.trust,
            self.relationship.playfulness,
            self.relationship.frustration,
            self.relationship.curiosity,
            self.relationship.routine_familiarity
        ));
        out.push_str("  },\n");

        out.push_str("  \"activity_counts\": {");
        let ac_entries: Vec<String> = self
            .activity_counts
            .iter()
            .map(|(k, v)| format!("\"{}\": {}", json_escape(k), v))
            .collect();
        out.push_str(&ac_entries.join(", "));
        out.push_str("},\n");

        out.push_str("  \"preferences\": [\n");
        for (idx, p) in self.preferences.iter().enumerate() {
            let comma = if idx + 1 < self.preferences.len() { "," } else { "" };
            out.push_str(&format!(
                "    {{\"key\": \"{}\", \"value\": \"{}\", \"category\": \"{}\", \"confidence\": {:.2}, \"count\": {}}}{}\n",
                json_escape(&p.key),
                json_escape(&p.value),
                json_escape(&p.category),
                p.confidence.clamp(0.1, 1.0),
                p.count,
                comma
            ));
        }
        out.push_str("  ],\n");

        let lines: Vec<String> = self
            .recent_ai_lines
            .iter()
            .map(|s| format!("\"{}\"", json_escape(s)))
            .collect();
        out.push_str(&format!("  \"recent_ai_lines\": [{}]\n", lines.join(", ")));
        out.push_str("}\n");
        out
    }

    pub fn save(&self) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, self.to_json())?;
        if self.path.exists() {
            let _ = fs::remove_file(&self.path);
        }
        fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    pub fn record_activity(&mut self, activity: &str) {
        if !self.settings.memory_enabled || is_sensitive_text(activity) {
            return;
        }
        *self.activity_counts.entry(activity.to_lowercase()).or_insert(0) += 1;
        let _ = self.save();
    }

    /// Adds or updates a deduplicated non-sensitive preference, increasing its
    /// confidence gradually on repeated observations.
    pub fn upsert_preference(&mut self, key: &str, value: &str, category: &str) -> bool {
        if !self.settings.memory_enabled {
            return false;
        }
        let k = key.trim();
        let v = value.trim();
        if k.is_empty() || v.is_empty() || is_sensitive_text(k) || is_sensitive_text(v) {
            return false;
        }
        if let Some(existing) = self.preferences.iter_mut().find(|p| p.key.eq_ignore_ascii_case(k)) {
            if existing.value.eq_ignore_ascii_case(v) {
                existing.count += 1;
                existing.confidence = (existing.confidence + 0.10).min(1.0);
            } else {
                existing.value = v.to_string();
                existing.category = category.to_string();
                existing.count += 1;
                existing.confidence = 0.55;
            }
        } else {
            if self.preferences.len() >= MAX_PREFERENCES {
                if let Some(idx) = self
                    .preferences
                    .iter()
                    .enumerate()
                    .min_by(|a, b| a.1.confidence.partial_cmp(&b.1.confidence).unwrap_or(std::cmp::Ordering::Equal))
                    .map(|(i, _)| i)
                {
                    self.preferences.remove(idx);
                }
            }
            self.preferences.push(Preference {
                key: k.to_string(),
                value: v.to_string(),
                category: category.to_string(),
                confidence: 0.45,
                count: 1,
            });
        }
        let _ = self.save();
        true
    }

    pub fn push_ai_line(&mut self, line: &str) {
        if is_sensitive_text(line) {
            return;
        }
        while self.recent_ai_lines.len() >= MAX_RECENT_AI_LINES {
            self.recent_ai_lines.pop_front();
        }
        self.recent_ai_lines.push_back(line.to_string());
        let _ = self.save();
    }

    pub fn clear_learned(&mut self) {
        self.activity_counts.clear();
        self.preferences.clear();
        self.recent_ai_lines.clear();
        self.pending_tastes.clear();
        let _ = self.save();
    }

    pub fn reset_relationship(&mut self) {
        self.relationship.reset();
        let _ = self.save();
    }

    /// Requires at least 2 repeated observations before saving a taste preference
    /// so single-visit browsing is never mistaken for a permanent preference.
    pub fn observe_taste(&mut self, key: &str, value: &str, category: &str) -> bool {
        if !self.settings.memory_enabled || !self.settings.taste_learning_enabled {
            return false;
        }
        let k = key.trim();
        let v = value.trim();
        if k.is_empty() || v.is_empty() || is_sensitive_text(k) || is_sensitive_text(v) {
            return false;
        }
        let sig = format!("{}={}", k.to_lowercase(), v.to_lowercase());
        let seen = self.pending_tastes.entry(sig).or_insert(0);
        *seen += 1;
        if *seen >= 2 {
            self.upsert_preference(k, v, category)
        } else {
            false
        }
    }

    pub fn delete_preference(&mut self, key: &str) -> bool {
        let before = self.preferences.len();
        self.preferences.retain(|p| !p.key.eq_ignore_ascii_case(key.trim()));
        if self.preferences.len() != before {
            let _ = self.save();
            true
        } else {
            false
        }
    }

    pub fn edit_preference(&mut self, key: &str, new_value: &str) -> bool {
        let k = key.trim();
        let v = new_value.trim();
        if k.is_empty() || v.is_empty() || is_sensitive_text(k) || is_sensitive_text(v) {
            return false;
        }
        if let Some(p) = self.preferences.iter_mut().find(|p| p.key.eq_ignore_ascii_case(k)) {
            p.value = v.to_string();
            p.confidence = 0.90; // Explicit user correction has high confidence
            p.count += 1;
            self.relationship.on_preference_correction();
            let _ = self.save();
            return true;
        }
        false
    }

    /// Compact non-sensitive context snippet fed into Gemini prompts.
    pub fn prompt_context(&self) -> String {
        if !self.settings.memory_enabled {
            return String::new();
        }
        let mut parts = Vec::new();
        if !self.activity_counts.is_empty() {
            let mut top: Vec<(&String, &u32)> = self.activity_counts.iter().collect();
            top.sort_by(|a, b| b.1.cmp(a.1));
            let summary: Vec<String> = top
                .into_iter()
                .take(4)
                .map(|(k, v)| format!("{k}:{v}"))
                .collect();
            parts.push(format!("Frequent activities: {}", summary.join(", ")));
        }
        let confident: Vec<String> = self
            .preferences
            .iter()
            .filter(|p| p.confidence >= 0.45)
            .take(6)
            .map(|p| format!("{}={}", p.key, p.value))
            .collect();
        if !confident.is_empty() {
            parts.push(format!("Saved preferences: {}", confident.join("; ")));
        }
        let joined = parts.join(" | ");
        joined.chars().take(320).collect()
    }

    /// Human-readable summary for the "View Saved Preferences" dialog.
    pub fn format_summary(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("Memory file: {}\n", self.path.display()));
        out.push_str(&format!(
            "Memory recording: {}\n\n",
            if self.settings.memory_enabled { "ON" } else { "OFF" }
        ));
        if self.activity_counts.is_empty() {
            out.push_str("Activity counts: (none yet)\n");
        } else {
            out.push_str("Activity counts:\n");
            let mut sorted: Vec<(&String, &u32)> = self.activity_counts.iter().collect();
            sorted.sort_by(|a, b| b.1.cmp(a.1));
            for (k, v) in sorted {
                out.push_str(&format!("  • {k}: {v}\n"));
            }
        }
        out.push('\n');
        if self.preferences.is_empty() {
            out.push_str("Saved preferences: (none yet)\n");
        } else {
            out.push_str("Saved preferences:\n");
            for p in &self.preferences {
                out.push_str(&format!(
                    "  • [{}] {} = {} ({:.0}%, seen {}×)\n",
                    p.category,
                    p.key,
                    p.value,
                    p.confidence * 100.0,
                    p.count
                ));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sensitive_filter() {
        assert!(is_sensitive_text("my password is 123"));
        assert!(is_sensitive_text("AQ.Ab8RN6fakekey"));
        assert!(is_sensitive_text("AIzaSyFakeKey"));
        assert!(!is_sensitive_text("prefers Egyptian Arabic casual humor"));
    }

    #[test]
    fn test_roundtrip_and_dedup() {
        let dir = std::env::temp_dir().join("desktop_buddy_mem_test");
        let path = dir.join("memory.json");
        let _ = fs::remove_file(&path);

        let mut mem = LocalMemory::load_from(path.clone());
        mem.record_activity("programming");
        mem.record_activity("programming");
        assert!(mem.upsert_preference("tone", "casual_egyptian", "dialogue"));
        assert!(mem.upsert_preference("tone", "casual_egyptian", "dialogue"));
        assert!(!mem.upsert_preference("secret", "my password", "private"));
        assert_eq!(mem.preferences.len(), 1);
        assert_eq!(mem.preferences[0].count, 2);
        assert!(mem.preferences[0].confidence > 0.5);

        let reloaded = LocalMemory::load_from(path.clone());
        assert_eq!(reloaded.activity_counts.get("programming"), Some(&2));
        assert_eq!(reloaded.preferences.len(), 1);
        assert_eq!(reloaded.preferences[0].value, "casual_egyptian");

        let mut cleared = reloaded;
        cleared.clear_learned();
        assert!(cleared.preferences.is_empty());
        assert!(cleared.activity_counts.is_empty());

        let _ = fs::remove_file(&path);
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn test_taste_observation_edit_and_delete() {
        let dir = std::env::temp_dir().join("desktop_buddy_taste_test");
        let path = dir.join("memory.json");
        let _ = fs::remove_file(&path);

        let mut mem = LocalMemory::load_from(path.clone());
        // Single sighting must NOT save as a preference yet
        assert!(!mem.observe_taste("content", "programming_tutorial", "taste"));
        assert!(mem.preferences.is_empty());
        // Second sighting promotes it
        assert!(mem.observe_taste("content", "programming_tutorial", "taste"));
        assert_eq!(mem.preferences.len(), 1);
        // Edit updates value & confidence
        assert!(mem.edit_preference("content", "anime"));
        assert_eq!(mem.preferences[0].value, "anime");
        assert!(mem.preferences[0].confidence >= 0.85);
        // Delete removes individual preference
        assert!(mem.delete_preference("content"));
        assert!(mem.preferences.is_empty());

        let _ = fs::remove_file(&path);
        let _ = fs::remove_dir(&dir);
    }
}
