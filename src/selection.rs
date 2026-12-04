use crate::adapter::PlaybackItem;
use crate::catalog::{Position, SearchHit};

fn parse_one_based_index(token: &str, total: usize) -> Result<usize, String> {
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("无效的编号：{token}"));
    }
    let one_based = token
        .parse::<usize>()
        .map_err(|_| format!("编号超出范围：{token}"))?;
    if one_based == 0 || one_based > total {
        return Err(format!("编号 {one_based} 超出范围（可选 1-{total}）"));
    }
    Ok(one_based - 1)
}

fn split_range(token: &str) -> Option<(&str, &str)> {
    for sep in ["..", "-", "~", "～"] {
        if let Some((start, end)) = token.split_once(sep) {
            return Some((start, end));
        }
    }
    None
}

/// Parses a 1-based multi-selection specification (e.g. `1,3,5`, `1-3`, `all`)
/// into deduplicated 0-based indices, preserving first-seen selection order.
pub fn parse_selection(input: &str, total: usize) -> Result<Vec<usize>, String> {
    let trimmed = input.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("q")
        || trimmed.eq_ignore_ascii_case("quit")
        || trimmed.eq_ignore_ascii_case("exit")
    {
        return Ok(Vec::new());
    }
    if total == 0 {
        return Err("没有可供选择的台词".into());
    }
    if trimmed.eq_ignore_ascii_case("all") || trimmed == "*" {
        return Ok((0..total).collect());
    }

    let mut seen = vec![false; total];
    let mut selected = Vec::new();
    let mut push = |idx: usize| {
        if !seen[idx] {
            seen[idx] = true;
            selected.push(idx);
        }
    };

    for token in trimmed
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '，' | ';' | '；'))
        .filter(|s| !s.is_empty())
    {
        if let Some((start_raw, end_raw)) = split_range(token) {
            if start_raw.is_empty() || end_raw.is_empty() {
                return Err(format!("无效的编号范围：{token}"));
            }
            let start = parse_one_based_index(start_raw, total)?;
            let end = parse_one_based_index(end_raw, total)?;
            if start <= end {
                for idx in start..=end {
                    push(idx);
                }
            } else {
                for idx in (end..=start).rev() {
                    push(idx);
                }
            }
        } else {
            let idx = parse_one_based_index(token, total)?;
            push(idx);
        }
    }

    Ok(selected)
}

/// Resolves 0-based hit indices into ordered playback positions.
pub fn select_positions(hits: &[SearchHit<'_>], indices: &[usize]) -> Result<Vec<Position>, String> {
    let mut positions = Vec::with_capacity(indices.len());
    for &idx in indices {
        let hit = hits
            .get(idx)
            .ok_or_else(|| format!("编号 {} 超出范围（可选 1-{}）", idx + 1, hits.len()))?;
        positions.push(hit.position.clone());
    }
    Ok(positions)
}

/// Resolves 0-based hit indices into ordered [`PlaybackItem`]s.
pub fn select_items(hits: &[SearchHit<'_>], indices: &[usize]) -> Result<Vec<PlaybackItem>, String> {
    let mut items = Vec::with_capacity(indices.len());
    for &idx in indices {
        let hit = hits
            .get(idx)
            .ok_or_else(|| format!("编号 {} 超出范围（可选 1-{}）", idx + 1, hits.len()))?;
        items.push(PlaybackItem {
            position: hit.position.clone(),
            speaker: hit.speaker.to_owned(),
            text: hit.text.to_owned(),
            language: None,
        });
    }
    Ok(items)
}
