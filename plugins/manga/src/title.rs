//! Deterministic title/volume parsing. No AI, no external data: naming and
//! splitting use fixed rules and filesystem structure only.

use crate::paths;

/// Parts of a multi-part volume (上 / 中 / 下).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    First,
    Second,
    Third,
}

impl Part {
    pub fn number(self) -> u32 {
        match self {
            Part::First => 1,
            Part::Second => 2,
            Part::Third => 3,
        }
    }
}

/// Identity of a volume for grouping/dedup purposes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum VolumeKey {
    Number(u32),
    Part(Part),
    Extra { label: String },
    Unknown,
}

/// Confidence of a volume classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    High,
    Low,
}

/// Keywords that mark a volume as non-mainline (never merged with the main
/// series numbers).
const EXTRA_KEYWORDS: &[&str] = &["外伝", "特装", "特典", "画集", "おまけ", "番外"];

/// Suffixes that indicate the first/second/third part of a volume.
const PART_SUFFIXES: &[(&str, Part)] = &[
    ("上巻", Part::First),
    ("中巻", Part::Second),
    ("下巻", Part::Third),
    ("上", Part::First),
    ("中", Part::Second),
    ("下", Part::Third),
];

/// Anything at or above this number at the tail of a name is treated as a
/// year/episode/page count, not a volume number.
const MAX_VOLUME_NUMBER: u32 = 500;

/// Normalize full-width digits (and 〇) to ASCII digits.
pub fn normalize_digits(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '０'..='９' => out.push((c as u32 - '０' as u32 + b'0' as u32) as u8 as char),
            '〇' => out.push('0'),
            _ => out.push(c),
        }
    }
    out
}

/// Parse a volume key from a folder or archive name. Fixed priority:
/// 第n巻/第n話 > vol(n)/v(n) > 上/中/下 > trailing number < 500 > extra keyword > Unknown.
pub fn parse_volume(name: &str) -> VolumeKey {
    let normalized = normalize_digits(name);

    // 第\d+巻 / 第\d+話 anywhere in the name.
    let mut search_from = 0usize;
    while let Some(rel) = normalized[search_from..].find('第') {
        let pos = search_from + rel;
        let rest = &normalized[pos + '第'.len_utf8()..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            let after = &rest[digits.len()..];
            if after.starts_with('巻') || after.starts_with('話') {
                if let Ok(n) = digits.parse() {
                    return VolumeKey::Number(n);
                }
            }
        }
        search_from = pos + '第'.len_utf8();
        if search_from >= normalized.len() {
            break;
        }
    }

    // vol / volume / v followed by digits.
    if let Some(n) = find_vol_number(&normalized) {
        return VolumeKey::Number(n);
    }

    // 上 / 中 / 下 (末尾、直前が空白・開き括弧・文字列先頭).
    if let Some(part) = find_part(&normalized) {
        return VolumeKey::Part(part);
    }

    // Trailing number inside parentheses or after whitespace (< 500).
    if let Some(n) = trailing_number(&normalized) {
        return VolumeKey::Number(n);
    }

    // Trailing `-NN` volume suffix such as `よわよわ先生-01`.
    let trimmed = normalized.trim_end();
    if let Some((prefix, suffix)) = trimmed.rsplit_once('-') {
        let suffix = suffix.trim();
        if !suffix.is_empty()
            && suffix.len() <= 3
            && suffix.chars().all(|c| c.is_ascii_digit())
            && prefix
                .chars()
                .next_back()
                .is_some_and(|c| !c.is_ascii_digit())
        {
            if let Ok(n) = suffix.parse::<u32>() {
                if n < MAX_VOLUME_NUMBER {
                    return VolumeKey::Number(n);
                }
            }
        }
    }

    // Extra keywords: gaiden, special edition, artbook, bonus, spin-off.
    for kw in EXTRA_KEYWORDS {
        if normalized.contains(kw) {
            return VolumeKey::Extra {
                label: kw.to_string(),
            };
        }
    }

    VolumeKey::Unknown
}

/// Find `vol`/`volume`/`v` + number anywhere in the name (word-boundary aware
/// for the bare `v` form).
fn find_vol_number(normalized: &str) -> Option<u32> {
    let lower = normalized.to_lowercase();

    // "volume" / "vol" forms: `vol`, `vol.`, `volume` followed by optional
    // spaces and digits.
    for pat in ["volume", "vol"] {
        let mut idx = 0;
        while let Some(pos) = lower[idx..].find(pat) {
            let pos = idx + pos;
            let after = lower[pos + pat.len()..].trim_start();
            let after = after.strip_prefix('.').unwrap_or(after).trim_start();
            let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                if let Ok(n) = digits.parse() {
                    return Some(n);
                }
            }
            idx = pos + pat.len();
        }
    }

    // Bare `v` form: `v01`, `v1`, `V2`. The `v` must not be preceded by an
    // alphanumeric char (avoids "novel", "cv01").
    let bytes = lower.as_bytes();
    for (i, c) in lower.char_indices() {
        if c != 'v' {
            continue;
        }
        let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if !prev_ok {
            continue;
        }
        let after = &lower[i + 1..];
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 2 || (digits.len() == 1 && lower.len() <= i + 2) {
            if let Ok(n) = digits.parse() {
                return Some(n);
            }
        }
    }
    None
}

/// 上 / 中 / 下 at the very end (optionally inside parentheses), preceded by
/// whitespace, an opening bracket, `巻`, or the start of the string.
fn find_part(normalized: &str) -> Option<Part> {
    let trimmed = normalized.trim_end();
    let inner = trimmed
        .strip_suffix(')')
        .or_else(|| trimmed.strip_suffix('）'))
        .unwrap_or(trimmed);
    for (suffix, part) in PART_SUFFIXES {
        let Some(rest) = inner.strip_suffix(suffix) else {
            continue;
        };
        if rest.is_empty() {
            return Some(*part);
        }
        match rest.chars().next_back() {
            Some(c) if c.is_whitespace() || c == '(' || c == '（' || c == '巻' => {
                return Some(*part)
            }
            _ => {}
        }
    }
    None
}

/// Trailing integer after whitespace or inside parentheses, below
/// `MAX_VOLUME_NUMBER`.
fn trailing_number(normalized: &str) -> Option<u32> {
    let trimmed = normalized.trim_end();
    let mut inner = trimmed;
    if let Some(rest) = inner.strip_suffix(')').or_else(|| inner.strip_suffix('）')) {
        inner = rest.trim_end();
    }
    let after = inner
        .rsplit_once(' ')
        .map(|(_, n)| n)
        .or_else(|| inner.rsplit_once('　').map(|(_, n)| n))
        .unwrap_or(inner);
    let after = after
        .strip_prefix('(')
        .or_else(|| after.strip_prefix('（'))
        .unwrap_or(after);
    if after.is_empty() || !after.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    match after.parse::<u32>() {
        Ok(n) if n < MAX_VOLUME_NUMBER => Some(n),
        _ => None,
    }
}

/// Strip a trailing volume token from a series-ish name.
///
/// Examples: `アオのハコ 7` -> `アオのハコ`, `foo v01` -> `foo`,
/// `foo 第1巻` -> `foo`, `foo 外伝` -> `foo`.
pub fn strip_volume_token(name: &str) -> String {
    let mut current = normalize_digits(name).trim_end().to_string();

    for _ in 0..4 {
        let before = current.clone();
        let lower = current.to_lowercase();

        // 第\d+巻 / 第\d+話 at the end.
        if let Some(pos) = current.rfind('第') {
            let rest = &current[pos + '第'.len_utf8()..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                let after = &rest[digits.len()..];
                if after.starts_with('巻') || after.starts_with('話') {
                    current = current[..pos].trim_end().to_string();
                    continue;
                }
            }
        }

        // `vol`/`volume` + number or range at the end.
        let mut stripped_tail = false;
        for pat in ["volume", "vol"] {
            if let Some(pos) = lower.rfind(pat) {
                let consumed = trimmed_volume_tail(&lower[pos + pat.len()..], true);
                if consumed {
                    current = current[..pos].trim_end().to_string();
                    stripped_tail = true;
                    break;
                }
            }
        }
        if stripped_tail {
            continue;
        }

        // Bare `vNN` / `vNNfix` at the end.
        if let Some(pos) = lower.rfind('v') {
            let prev_ok = pos == 0
                || !lower[..pos]
                    .chars()
                    .next_back()
                    .map(|c| c.is_ascii_alphanumeric())
                    .unwrap_or(false);
            if prev_ok && trimmed_volume_tail(&lower[pos + 1..], false) {
                current = current[..pos].trim_end().to_string();
                continue;
            }
        }

        // Trailing `-NN` / ` - NN` volume suffix (`よわよわ先生-01`).
        if let Some((prefix, suffix)) = lower.rsplit_once('-') {
            let suffix = suffix.trim();
            if !suffix.is_empty()
                && suffix.chars().all(|c| c.is_ascii_digit())
                && suffix.len() <= 3
                && prefix
                    .chars()
                    .next_back()
                    .is_some_and(|c| !c.is_ascii_digit())
            {
                current = current[..prefix.trim_end().len()].trim_end().to_string();
                continue;
            }
        }

        // Trailing number < 500 (after whitespace or in parentheses).
        if trailing_number(&current).is_some() {
            let after = current
                .rsplit_once(' ')
                .map(|(_, t)| t)
                .or_else(|| current.rsplit_once('　').map(|(_, t)| t))
                .unwrap_or(&current);
            let end = current.len() - after.len();
            current = current[..end].trim_end().to_string();
            continue;
        }

        // 上 / 中 / 下 at the end.
        if find_part(&current).is_some() {
            for (suffix, _) in PART_SUFFIXES {
                if let Some(rest) = current.strip_suffix(suffix) {
                    current = rest.trim_end().to_string();
                    break;
                }
            }
            if current != before {
                continue;
            }
        }

        // Extra keyword at the end.
        for kw in EXTRA_KEYWORDS {
            if let Some(pos) = current.rfind(kw) {
                if current[pos + kw.len()..].trim().is_empty() {
                    current = current[..pos].trim_end().to_string();
                    break;
                }
            }
        }
        if current == before {
            break;
        }
    }

    current
}

/// Whether `rest` is a volume suffix up to the end of the string, allowing
/// ranges (` 01-06`) and fix markers (`fix`).
fn trimmed_volume_tail(rest: &str, allow_separator: bool) -> bool {
    let mut s = rest;
    if allow_separator {
        s = s.trim_start();
        s = s.strip_prefix('.').unwrap_or(s).trim_start();
    }
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 || digits > 4 {
        return false;
    }
    s = &s[digits..];
    s = s.trim_start();
    if let Some(after_dash) = s.strip_prefix('-').or_else(|| s.strip_prefix('~')) {
        let after_dash = after_dash.trim_start();
        let d2 = after_dash
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .count();
        if d2 == 0 || d2 > 4 {
            return false;
        }
        s = &after_dash[d2..];
    }
    let tail = s.trim();
    tail.is_empty()
        || tail.eq_ignore_ascii_case("fix")
        || tail.eq_ignore_ascii_case("fixed")
        || tail.eq_ignore_ascii_case("end")
}

/// Clean a release-style candidate into a series-ish name for deterministic
/// fallback and search queries. Removes archive extensions, volume tokens,
/// known release-site prefixes, and leading author bracket groups.
pub fn clean_series_candidate(name: &str) -> String {
    let mut s = name.trim();
    for ext in [".cbz", ".zip", ".rar", ".7z"] {
        if s.to_lowercase().ends_with(ext) {
            s = &s[..s.len() - ext.len()];
            break;
        }
    }
    let mut candidate = strip_volume_token(s);
    // Repeatedly strip a site prefix such as `13DL.ME-` or `DLRAW.AC_`.
    loop {
        let lower = candidate.to_lowercase();
        let prefix_len = ["13dl.me-", "13dl.me_", "dlraw.ac_", "dlraw.ac-"]
            .iter()
            .find_map(|p| lower.strip_prefix(p).map(|_| p.len()));
        if let Some(len) = prefix_len {
            candidate = candidate[len..].trim().to_string();
        } else {
            break;
        }
    }
    // Leading bracket groups are commonly uploader/scanlator/author names.
    loop {
        let trimmed = candidate.trim_start();
        let close = if trimmed.starts_with('[') {
            Some(']')
        } else if trimmed.starts_with('【') {
            Some('】')
        } else {
            None
        };
        let Some(close) = close else { break };
        let Some(pos) = trimmed.find(close) else {
            break;
        };
        if pos > 64 {
            break;
        }
        candidate = trimmed[pos + close.len_utf8()..].trim_start().to_string();
    }
    candidate = candidate.replace('_', " ");
    candidate = collapse_whitespace(&candidate);
    candidate = candidate
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '–' | '—' | ':' | '：'))
        .to_string();
    candidate
}

fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pending_space = false;
    for c in s.chars() {
        if c.is_whitespace() {
            pending_space = true;
        } else {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(c);
        }
    }
    out
}

/// Extract short author/clue names from leading bracket groups.
pub fn extract_bracket_clues(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = name.trim();
    loop {
        let (open, close) = if rest.starts_with('[') {
            ('[', ']')
        } else if rest.starts_with('【') {
            ('【', '】')
        } else {
            break;
        };
        let _ = open;
        let Some(pos) = rest.find(close) else { break };
        if pos > 64 {
            break;
        }
        let inner = rest[close.len_utf8()..].trim_start();
        let group = rest[..pos].trim_start_matches(['[', '【']).trim();
        if !group.is_empty() {
            for part in group.split(['/', '／', ',', '、']) {
                let part = part.trim();
                if (1..=48).contains(&part.chars().count()) {
                    out.push(part.to_string());
                }
            }
        }
        rest = inner;
    }
    out
}

/// Longest common prefix of an iterator of strings.
pub fn longest_common_prefix<'a>(mut it: impl Iterator<Item = &'a str>) -> String {
    let first = match it.next() {
        Some(s) => s,
        None => return String::new(),
    };
    let mut prefix = first.to_string();
    for s in it {
        while !s.starts_with(&prefix) {
            prefix.pop();
            if prefix.is_empty() {
                return prefix;
            }
        }
    }
    prefix
}

/// Output filename for a volume: `{series} v{nn}.cbz`, `{series} extra-{label}.cbz`,
/// or the sanitized raw name for unknown volumes.
pub fn volume_file_name(series: &str, key: &VolumeKey, raw_name: &str) -> String {
    let series = paths::sanitize_filename(series);
    match key {
        VolumeKey::Number(n) => format!("{series} v{n:02}.cbz"),
        VolumeKey::Part(p) => format!("{series} v{:02}.cbz", p.number()),
        VolumeKey::Extra { label } => {
            format!("{series} extra-{}.cbz", paths::sanitize_filename(label))
        }
        VolumeKey::Unknown => format!("{}.cbz", paths::sanitize_filename(raw_name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fullwidth_digits_normalized() {
        assert_eq!(normalize_digits("第１巻"), "第1巻");
        assert_eq!(normalize_digits("１２３"), "123");
        assert_eq!(normalize_digits("〇"), "0");
    }

    #[test]
    fn parse_number_forms() {
        assert_eq!(parse_volume("第01巻"), VolumeKey::Number(1));
        assert_eq!(parse_volume("第1巻"), VolumeKey::Number(1));
        assert_eq!(parse_volume("第12話"), VolumeKey::Number(12));
        assert_eq!(parse_volume("v01"), VolumeKey::Number(1));
        assert_eq!(parse_volume("Vol. 1"), VolumeKey::Number(1));
        assert_eq!(parse_volume("Volume 3"), VolumeKey::Number(3));
        assert_eq!(parse_volume("アオのハコ 7"), VolumeKey::Number(7));
        assert_eq!(parse_volume("アオのハコ (7)"), VolumeKey::Number(7));
        assert_eq!(parse_volume("vol2"), VolumeKey::Number(2));
        assert_eq!(parse_volume("よわよわ先生-01"), VolumeKey::Number(1));
    }

    #[test]
    fn parse_part_forms() {
        assert_eq!(parse_volume("上"), VolumeKey::Part(Part::First));
        assert_eq!(parse_volume("中"), VolumeKey::Part(Part::Second));
        assert_eq!(parse_volume("下"), VolumeKey::Part(Part::Third));
        assert_eq!(parse_volume("アオのハコ 上"), VolumeKey::Part(Part::First));
        assert_eq!(parse_volume("アオのハコ(下)"), VolumeKey::Part(Part::Third));
        assert_eq!(parse_volume("下巻"), VolumeKey::Part(Part::Third));
    }

    #[test]
    fn trailing_year_or_large_number_is_not_volume() {
        assert_eq!(parse_volume("Chapter 2024"), VolumeKey::Unknown);
        assert_eq!(parse_volume("アオのハコ 500"), VolumeKey::Unknown);
        assert_eq!(parse_volume("1000"), VolumeKey::Unknown);
    }

    #[test]
    fn extra_keywords() {
        assert_eq!(
            parse_volume("アオのハコ 外伝"),
            VolumeKey::Extra {
                label: "外伝".into()
            }
        );
        assert_eq!(
            parse_volume("画集"),
            VolumeKey::Extra {
                label: "画集".into()
            }
        );
        assert_eq!(
            parse_volume("アオのハコ おまけ"),
            VolumeKey::Extra {
                label: "おまけ".into()
            }
        );
    }

    #[test]
    fn unknown_falls_through() {
        assert_eq!(parse_volume("readme"), VolumeKey::Unknown);
        assert_eq!(parse_volume("スキャン差分"), VolumeKey::Unknown);
        assert_eq!(parse_volume(""), VolumeKey::Unknown);
    }

    #[test]
    fn series_from_name() {
        assert_eq!(strip_volume_token("アオのハコ 7"), "アオのハコ");
        assert_eq!(strip_volume_token("アオのハコ 第1巻"), "アオのハコ");
        assert_eq!(strip_volume_token("foo v01"), "foo");
        assert_eq!(strip_volume_token("foo Vol. 2"), "foo");
        assert_eq!(strip_volume_token("Aoi no Hako"), "Aoi no Hako");
        assert_eq!(strip_volume_token("アオのハコ 上"), "アオのハコ");
        assert_eq!(strip_volume_token("アオのハコ 外伝"), "アオのハコ");
    }

    #[test]
    fn embedded_and_ranged_volume_tokens() {
        assert_eq!(
            parse_volume("13DL.me_[三月] ひなこのーと 第03巻"),
            VolumeKey::Number(3)
        );
        assert_eq!(
            strip_volume_token("[Y.A×楠本弘樹] 八男って、それはないでしょう！ 第17巻"),
            "[Y.A×楠本弘樹] 八男って、それはないでしょう！"
        );
        assert_eq!(
            strip_volume_token("13DL.ME-Ore no Kouhai  vol 01-06"),
            "13DL.ME-Ore no Kouhai"
        );
        assert_eq!(strip_volume_token("hinakonote v04fix"), "hinakonote");
        assert_eq!(strip_volume_token("よわよわ先生-01"), "よわよわ先生");
        assert_eq!(
            clean_series_candidate("13DL.me_[三月] ひなこのーと 第03巻.cbz"),
            "ひなこのーと"
        );
        assert_eq!(
            clean_series_candidate("[Y.A×楠本弘樹] 八男って、それはないでしょう！"),
            "八男って、それはないでしょう！"
        );
        assert_eq!(
            clean_series_candidate("DLRAW.AC_Make_Heroine_Ga_Osugiru vol 01-05"),
            "Make Heroine Ga Osugiru"
        );
        assert_eq!(
            extract_bracket_clues("[Y.A×楠本弘樹] 八男って"),
            vec!["Y.A×楠本弘樹"]
        );
    }

    #[test]
    fn longest_common_prefix_works() {
        assert_eq!(
            longest_common_prefix(["Vol 01", "Vol 02", "Vol 03"].iter().copied()),
            "Vol 0"
        );
        assert_eq!(longest_common_prefix(["a", "b"].iter().copied()), "");
        assert_eq!(longest_common_prefix(["same"].iter().copied()), "same");
    }

    #[test]
    fn volume_file_names() {
        let series = "アオのハコ";
        assert_eq!(
            volume_file_name(series, &VolumeKey::Number(1), "x"),
            "アオのハコ v01.cbz"
        );
        assert_eq!(
            volume_file_name(series, &VolumeKey::Number(100), "x"),
            "アオのハコ v100.cbz"
        );
        assert_eq!(
            volume_file_name(series, &VolumeKey::Part(Part::Second), "x"),
            "アオのハコ v02.cbz"
        );
        assert_eq!(
            volume_file_name(
                series,
                &VolumeKey::Extra {
                    label: "外伝".into()
                },
                "x"
            ),
            "アオのハコ extra-外伝.cbz"
        );
        assert_eq!(
            volume_file_name(series, &VolumeKey::Unknown, "スキャン 差分"),
            "スキャン 差分.cbz"
        );
        assert_eq!(
            volume_file_name("a/b", &VolumeKey::Number(1), "x"),
            "a b v01.cbz"
        );
    }
}
