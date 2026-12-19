use super::Metadata;
use std::collections::{HashMap, HashSet};

pub struct Change {
    pub name: &'static str,
    pub a: String,
    pub b: String,
}

// Count rather than deduplicate: repeating a tag can affect conditioning.
fn unmatched<'a>(a: &'a str, b: &str) -> Vec<&'a str> {
    fn tags(s: &str) -> impl Iterator<Item = &str> {
        s.split([',', '\n'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
    let mut counts = HashMap::new();
    for tag in tags(b) {
        *counts.entry(tag).or_insert(0usize) += 1;
    }
    tags(a)
        .filter(|tag| match counts.get_mut(tag) {
            Some(n) if *n > 0 => {
                *n -= 1;
                false
            }
            _ => true,
        })
        .collect()
}

impl Metadata {
    pub fn recipe(&self) -> String {
        let mut lines = Vec::new();
        if let Some(s) = &self.positive {
            lines.push(format!("正向提示词: {s}"));
        }
        if let Some(s) = &self.negative {
            lines.push(format!("负向提示词: {s}"));
        }
        for (name, value) in &self.fields {
            lines.push(format!("{name}: {value}"));
        }
        lines.join("\n")
    }

    pub fn changes(&self, other: &Self) -> Vec<Change> {
        let mut changes = Vec::new();
        for (name, a, b) in [
            ("正向提示词", &self.positive, &other.positive),
            ("负向提示词", &self.negative, &other.negative),
        ] {
            if a == b {
                continue;
            }
            let (Some(a), Some(b)) = (a, b) else {
                let state = |s: &Option<String>| {
                    if s.is_some() {
                        "已解析"
                    } else {
                        "未解析"
                    }
                };
                changes.push(Change {
                    name,
                    a: state(a).into(),
                    b: state(b).into(),
                });
                continue;
            };
            let left = unmatched(a, b).join(", ");
            let right = unmatched(b, a).join(", ");
            // A pure reorder is not the same prompt. Show original order.
            let (a, b) = if left.is_empty() && right.is_empty() {
                (a.clone(), b.clone())
            } else {
                (left, right)
            };
            changes.push(Change { name, a, b });
        }
        let mut seen = HashSet::new();
        for &(name, _) in self.fields.iter().chain(&other.fields) {
            if !seen.insert(name) {
                continue;
            }
            let lookup = |data: &Self| {
                data.fields
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| v.clone())
            };
            let (a, b) = (lookup(self), lookup(other));
            if a != b {
                changes.push(Change {
                    name,
                    a: a.unwrap_or_default(),
                    b: b.unwrap_or_default(),
                });
            }
        }
        changes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn differences_keep_order_duplicates_and_one_sided_fields() {
        let mut a = Metadata {
            positive: Some("sun, snow, sun, sky".into()),
            ..Default::default()
        };
        let mut b = Metadata {
            positive: Some("sky, sun, wind".into()),
            ..Default::default()
        };
        a.fields.push(("Steps", "20".into()));
        b.fields.push(("Steps", "20".into()));
        b.fields.push(("Seed", "0".into()));
        let diff = a.changes(&b);
        assert_eq!(diff.len(), 2);
        assert_eq!(diff[0].a, "snow, sun");
        assert_eq!(diff[0].b, "wind");
        assert_eq!(diff[1].name, "Seed");
        assert!(a.changes(&a).is_empty());
        a.positive = Some("wind, sky, sun".into());
        assert_eq!(a.changes(&b)[0].a, "wind, sky, sun");
    }
}
