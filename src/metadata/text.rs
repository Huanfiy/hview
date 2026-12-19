//! Trace a sampler input, not arbitrary upstream strings (which can be the
//! opposite conditioning, an inactive branch, a template, or a whole list).
use super::{link, Value};

pub(super) fn resolve(graph: &Value, port: &Value, role: &str) -> Option<String> {
    // Bound both cycles and branching templates in untrusted PNGs.
    let mut budget = 256;
    trace(graph, port, role, 32, &mut budget)
}

fn trace(
    graph: &Value,
    port: &Value,
    role: &str,
    depth: usize,
    budget: &mut usize,
) -> Option<String> {
    *budget = budget.checked_sub(1)?;
    if let Some(s) = port.as_str() {
        return Some(s.to_owned());
    }
    let node = &graph[link(port)?];
    let i = &node["inputs"];
    let kind = node["class_type"].as_str().unwrap_or_default();
    let slot = port.get(1)?.as_u64()?;
    let depth = depth.checked_sub(1)?;
    let mut follow = |v: &Value| trace(graph, v, role, depth, budget);
    match kind {
        "ConditioningZeroOut" => Some(String::new()),
        "PreviewAny" if slot == 0 => follow(&i["source"]),
        "ComfySwitchNode" if slot == 0 => {
            let branch = if i["switch"].as_bool()? {
                "on_true"
            } else {
                "on_false"
            };
            follow(&i[branch])
        }
        "StringFormat" if slot == 0 => format_text(i["f_string"].as_str()?, |key| {
            follow(&i[format!("values.{key}")])
        }),
        "GetItemFromList" if slot == 0 => pick_line(graph, i),
        "HuanAnimaCamera" if slot == 0 => camera_tags(i["camera_state"].as_str()?),
        "RegexExtract" | "RegexReplace" | "StringLength" | "ComfyMathExpression" => None,
        _ => {
            let mut sources = [role, "conditioning", "text", "prompt", "string", "value"]
                .into_iter()
                .filter_map(|name| i.get(name))
                .filter(|v| v.is_string() || link(v).is_some());
            let source = sources.next()?;
            if sources.next().is_some() {
                return None;
            }
            follow(source)
        }
    }
}

// ComfyUI uses Python str.format. Support simple named fields and escaped
// braces only. Never reinterpret braces in a substituted prompt.
fn format_text(mut s: &str, mut field: impl FnMut(&str) -> Option<String>) -> Option<String> {
    const LIMIT: usize = 64 * 1024;
    let mut out = String::new();
    while let Some(n) = s.find(['{', '}']) {
        let (literal, rest) = s.split_at(n);
        out.push_str(literal);
        if rest.starts_with("{{") || rest.starts_with("}}") {
            out.push_str(&rest[..1]);
            s = &rest[2..];
        } else {
            let (key, tail) = rest.strip_prefix('{')?.split_once('}')?;
            if key.is_empty() || !key.bytes().all(|c| c.is_ascii_alphabetic()) {
                return None;
            }
            out.push_str(&field(key)?);
            s = tail;
        }
        if out.len() > LIMIT {
            return None;
        }
    }
    out.push_str(s);
    (out.len() <= LIMIT).then_some(out)
}

fn inputs<'a>(g: &'a Value, port: &Value, kind: &str, slot: u64) -> Option<&'a Value> {
    let node = &g[link(port)?];
    (node["class_type"] == kind && port.get(1)? == slot).then_some(&node["inputs"])
}

// Recognize the line picker structurally, including the line-count branch.
// Do not run regexes or math expressions supplied by the file.
fn pick_line(g: &Value, i: &Value) -> Option<String> {
    let list = inputs(g, &i["list"], "RegexExtract", 1)?;
    let index = inputs(g, &i["index"], "ComfyMathExpression", 1)?;
    let len = inputs(g, &index["values.b"], "StringLength", 0)?;
    let strip = inputs(g, &len["string"], "RegexReplace", 0)?;
    if list["mode"] != "All Matches"
        || list["regex_pattern"] != r"\S[^\r\n]*|\A(?=\s*\Z)"
        || index["expression"] != "(a - 1) % (b + 1)"
        || strip["regex_pattern"] != r"[^\n]+"
        || strip["replace"] != ""
        || strip["count"] != 0
        || link(&strip["string"])? != link(&i["list"])?
        || strip["string"].get(1)? != 0
    {
        return None;
    }
    let a = draw(g, &index["values.a"], 32)?;
    let mut lines = list["string"]
        .as_str()?
        .split(['\r', '\n'])
        .map(str::trim_start)
        .filter(|s| !s.is_empty());
    let count = lines.clone().count();
    if count == 0 {
        return Some(String::new());
    }
    let n = (a - 1).rem_euclid(count as i128) as usize;
    lines.nth(n).map(str::to_owned)
}

fn draw(g: &Value, port: &Value, depth: usize) -> Option<i128> {
    if let Some(i) = inputs(g, port, "ComfyMathExpression", 1) {
        if i["expression"] != "(a * 48271 + 1) % 2147483647" {
            return None;
        }
        // The intermediate product can exceed u64, even for 53-bit seeds.
        let a = draw(g, &i["values.a"], depth.checked_sub(1)?)?;
        return Some((a * 48271 + 1).rem_euclid(2147483647));
    }
    let value = if let Some(i) = inputs(g, port, "SeedNode", 0) {
        &i["seed"]
    } else if let Some(i) = inputs(g, port, "PrimitiveInt", 0) {
        &i["value"]
    } else {
        port
    };
    value
        .as_u64()
        .map(i128::from)
        .or_else(|| value.as_i64().map(i128::from))
}

// HuanAnimaCamera v1, Anima tags output only (not weighted or Qwen).
fn camera_tags(raw: &str) -> Option<String> {
    let state: Value = serde_json::from_str(raw).ok()?;
    if state["schema"] != "huan_anima.camera"
        || state["schema_version"] != 1
        || state.get("anima_style").is_some_and(|s| s != "tags")
    {
        return None;
    }
    // The plugin normalizes angles to tenths before choosing a sector.
    let tenth = |n: f64| (n * 10.).round_ties_even() / 10.;
    let yaw = tenth(state["yaw_deg"].as_f64()? % 360.).rem_euclid(360.);
    let elevation = tenth(state["elevation_deg"].as_f64()?);
    let angle = match ((yaw + 22.5) / 45.) as u8 % 8 {
        0 => "straight-on",
        1 | 7 => "three quarter view",
        2 | 6 => "from side",
        3 | 5 => "from behind, from side",
        _ => "from behind",
    };
    let height = if elevation < -15. {
        ", from below"
    } else if elevation < 15. {
        ""
    } else {
        ", from above"
    };
    let frame = match state["framing"].as_str()? {
        "wide" => "wide shot",
        "full_body" => "full body",
        "medium" => "cowboy shot",
        "close_up" => "upper body",
        "extreme_close_up" => "close-up",
        _ => return None,
    };
    Some(format!("{angle}{height}, {frame}"))
}

#[cfg(test)]
mod tests {
    use crate::metadata::Metadata;
    use serde_json::{json, Value};

    fn graph() -> Value {
        json!({
            "k":{"class_type":"KSampler","inputs":{"positive":["enc",0],"negative":"","seed":["seed",0]}},
            "enc":{"class_type":"CLIPTextEncode","inputs":{"text":["preview",0]}},
            "preview":{"class_type":"PreviewAny","inputs":{"source":["switch",0]}},
            "switch":{"class_type":"ComfySwitchNode","inputs":{"switch":true,"on_true":["fmt",0],"on_false":"plain"}},
            "fmt":{"class_type":"StringFormat","inputs":{"f_string":"{{{b}}}, {a}","values.a":["cam",0],"values.b":["sub:pick",0]}},
            "cam":{"class_type":"HuanAnimaCamera","inputs":{"camera_state":json!({
                "schema":"huan_anima.camera","schema_version":1,"yaw_deg":40,"elevation_deg":50,"framing":"full_body","anima_style":"tags"
            }).to_string()}},
            "sub:pick":{"class_type":"GetItemFromList","inputs":{"list":["lines",1],"index":["index",1]}},
            "lines":{"class_type":"RegexExtract","inputs":{"string":"red\r\n  \nblue\n  green {a}","regex_pattern":r"\S[^\r\n]*|\A(?=\s*\Z)","mode":"All Matches"}},
            "strip":{"class_type":"RegexReplace","inputs":{"string":["lines",0],"regex_pattern":r"[^\n]+","replace":"","count":0}},
            "len":{"class_type":"StringLength","inputs":{"string":["strip",0]}},
            "index":{"class_type":"ComfyMathExpression","inputs":{"expression":"(a - 1) % (b + 1)","values.a":["next",1],"values.b":["len",0]}},
            "next":{"class_type":"ComfyMathExpression","inputs":{"expression":"(a * 48271 + 1) % 2147483647","values.a":["seed",0]}},
            "seed":{"class_type":"SeedNode","inputs":{"seed":18446744073709551610u64}}
        })
    }

    fn parse(g: &Value) -> Metadata {
        Metadata::from_raw(vec![("prompt".into(), g.to_string())])
    }

    #[test]
    fn dynamic_prompt_tracks_selected_branch_and_exact_seed() {
        let mut g = graph();
        let d = parse(&g);
        assert_eq!(
            d.positive.as_deref(),
            Some("{green {a}}, three quarter view, from above, full body")
        );
        assert_eq!(d.fields, [("Seed", "18446744073709551610".into())]);
        g["switch"]["inputs"]["switch"] = json!(false);
        g["fmt"]["inputs"]["values.a"] = json!(["missing", 0]);
        assert_eq!(parse(&g).positive.as_deref(), Some("plain"));
    }

    #[test]
    fn never_pass_off_partial_results_as_prompts() {
        for (node, key, value) in [
            ("next", "expression", json!("a + 3")),
            ("next", "values.a", json!(["next", 1])),
            ("fmt", "values.a", json!(["cam", 1])),
            ("fmt", "values.a", json!(["fmt", 0])),
            ("lines", "regex_pattern", json!(".*")),
        ] {
            let mut g = graph();
            g[node]["inputs"][key] = value;
            let d = parse(&g);
            assert!(d.positive.is_none());
            assert_eq!(d.negative.as_deref(), Some(""));
        }
    }
}
