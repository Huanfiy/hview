//! Read only PNG text chunks before IDAT. Never run workflow code.
mod compare;
mod text;
mod workflow;
use serde_json::Value;
use std::{
    collections::{HashSet, VecDeque},
    fs::File,
    io::BufReader,
    path::Path,
};

#[derive(Default)]
pub struct Metadata {
    pub fields: Vec<(&'static str, String)>,
    pub positive: Option<String>,
    pub negative: Option<String>,
    pub candidates: Vec<String>,
    pub used_workflow: bool,
    pub raw: Vec<(String, String)>,
}

fn link(v: &Value) -> Option<&str> {
    v.as_array()?.first()?.as_str()
}
// Follow only upstream graph edges; unrelated samplers and encoders must not
// leak into the displayed parameters. Cyclic custom graphs are valid input.
enum Find<'a> {
    Sampler,
    Field(&'a str),
}
fn sampler(v: &Value) -> bool {
    matches!(
        v["class_type"].as_str(),
        Some("KSampler" | "KSamplerAdvanced")
    )
}
fn upstream<'a>(graph: &'a Value, start: &str, find: Find<'_>) -> Option<&'a Value> {
    let mut pending = VecDeque::from([start]);
    let mut seen = HashSet::new();
    while let Some(id) = pending.pop_front() {
        if !seen.insert(id) {
            continue;
        }
        let Some(inputs) = graph[id]["inputs"].as_object() else {
            continue;
        };
        match find {
            Find::Field(key) => {
                if let Some(value) = inputs.get(key).filter(|v| v.is_number() || v.is_string()) {
                    return Some(value);
                }
            }
            Find::Sampler if sampler(&graph[id]) => return Some(&graph[id]),
            _ => (),
        }
        for (name, value) in inputs {
            if let Some(next) = link(value) {
                if matches!(
                    name.as_str(),
                    "samples" | "images" | "model" | "conditioning" | "text"
                ) {
                    pending.push_front(next)
                } else {
                    pending.push_back(next)
                }
            }
        }
    }
    None
}

fn parameter<'a>(graph: &'a Value, port: &'a Value) -> Option<&'a Value> {
    let id = link(port)?;
    if graph[id]["class_type"] == "SeedNode" {
        return (port.get(1)? == 0).then_some(&graph[id]["inputs"]["seed"]);
    }
    upstream(graph, id, Find::Field("value"))
}

// Only count a LoRA weight if the corresponding model/CLIP output actually
// reaches this sampler. A loader can be wired on one side but not the other.
fn active_loras(g: &Value, sampler: &Value) -> Vec<String> {
    let mut pending = vec![
        &sampler["model"],
        &sampler["positive"],
        &sampler["negative"],
    ];
    let mut seen = HashSet::new();
    let mut loaders = Vec::new();
    while let Some(port) = pending.pop() {
        let (Some(id), Some(slot)) = (link(port), port.get(1).and_then(Value::as_u64)) else {
            continue;
        };
        if !seen.insert((id, slot)) {
            continue;
        }
        let i = &g[id]["inputs"];
        match g[id]["class_type"].as_str() {
            Some("LoraLoader" | "LoraLoaderModelOnly") => {
                if !loaders.contains(&id) {
                    loaders.push(id);
                }
                pending.push(if slot == 0 { &i["model"] } else { &i["clip"] });
            }
            Some("ComfySwitchNode") => match i["switch"].as_bool() {
                Some(true) => pending.push(&i["on_true"]),
                Some(false) => pending.push(&i["on_false"]),
                None => (),
            },
            _ => pending.extend([&i["model"], &i["clip"], &i["conditioning"]]),
        }
    }
    let mut out = Vec::new();
    for id in loaders {
        let i = &g[id]["inputs"];
        let Some(name) = i["lora_name"].as_str() else {
            continue;
        };
        let mut weights = Vec::new();
        for (slot, key, label) in [(0, "strength_model", "模型"), (1, "strength_clip", "CLIP")] {
            if seen.contains(&(id, slot)) {
                if let Some(w) = i[key].as_f64().filter(|w| *w != 0.) {
                    weights.push(format!("{label} {w}"));
                }
            }
        }
        if !weights.is_empty() {
            out.push(format!("{name} · {}", weights.join(" / ")));
        }
    }
    out
}

fn prompt_node(kind: &str) -> bool {
    let k = kind.to_ascii_lowercase();
    k.contains("textencode")
        || k.contains("prompt")
        || k.contains("textbox")
        || k.contains("multiline")
        || matches!(k.as_str(), "text" | "primitivestring" | "string literal")
}
fn candidates(graph: &Value, out: &mut Vec<String>) {
    let Some(nodes) = graph.as_object() else {
        return;
    };
    for node in nodes.values() {
        let kind = node["class_type"].as_str().unwrap_or_default();
        let Some(inputs) = node["inputs"].as_object() else {
            continue;
        };
        for (key, value) in inputs {
            let Some(s) = value.as_str() else { continue };
            if !(matches!(
                key.as_str(),
                "prompt"
                    | "positive_prompt"
                    | "negative_prompt"
                    | "positive"
                    | "negative"
                    | "text_g"
                    | "text_l"
                    | "clip_l"
                    | "t5xxl"
            ) || (prompt_node(kind)
                && (matches!(key.as_str(), "text" | "value" | "string")
                    || key.starts_with("candidate_"))))
            {
                continue;
            }
            if s.trim().is_empty()
                || matches!(
                    s,
                    "fixed" | "randomize" | "increment" | "decrement" | "enable" | "disable"
                )
                || out.iter().any(|t| t.trim() == s.trim())
            {
                continue;
            }
            if out.len() >= 12 {
                return;
            }
            out.push(s.to_owned());
        }
    }
}
impl Metadata {
    fn parse_graph(&mut self, g: &Value) {
        let Some(nodes) = g.as_object() else { return };
        let outputs: Vec<_> = nodes
            .values()
            .filter(|n| n["class_type"] == "SaveImage")
            .collect();
        let selected = if outputs.len() == 1 {
            link(&outputs[0]["inputs"]["images"]).and_then(|id| upstream(g, id, Find::Sampler))
        } else {
            None
        };
        let mut samplers = nodes.values().filter(|n| sampler(n));
        let Some(node) = selected.or_else(|| {
            let s = samplers.next()?;
            samplers.next().is_none().then_some(s)
        }) else {
            return;
        };
        let i = &node["inputs"];
        if let Some(model) = link(&i["model"]) {
            if let Some(name) = upstream(g, model, Find::Field("ckpt_name"))
                .or_else(|| upstream(g, model, Find::Field("unet_name")))
                .and_then(|v| v.as_str())
            {
                self.fields.push(("模型", name.to_owned()));
            }
        }
        for (label, key) in [
            ("Seed", "seed"),
            ("Seed", "noise_seed"),
            ("Steps", "steps"),
            ("CFG", "cfg"),
            ("采样器", "sampler_name"),
            ("调度器", "scheduler"),
            ("降噪", "denoise"),
        ] {
            let v = &i[key];
            let v = parameter(g, v).unwrap_or(v);
            if v.is_string() || v.is_number() {
                self.fields.push((
                    label,
                    v.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string()),
                ));
            }
        }
        let loras = active_loras(g, i);
        if !loras.is_empty() {
            self.fields.push(("LoRA", loras.join("\n")));
        }
        self.positive = text::resolve(g, &i["positive"], "positive");
        self.negative = text::resolve(g, &i["negative"], "negative");
    }

    fn from_raw(raw: Vec<(String, String)>) -> Self {
        let mut data = Self {
            raw,
            ..Self::default()
        };
        for source in ["prompt", "workflow"] {
            let Some(graph) = data
                .raw
                .iter()
                .filter(|(key, _)| key == source)
                .find_map(|(_, s)| serde_json::from_str::<Value>(s).ok())
            else {
                continue;
            };
            let graph = if source == "workflow" {
                workflow::normalize(graph)
            } else {
                graph
            };
            let mut parsed = Self::default();
            parsed.parse_graph(&graph);
            let have_sampler =
                !data.fields.is_empty() || data.positive.is_some() || data.negative.is_some();
            for (key, value) in parsed.fields {
                // An executed graph can deliberately disable a loader present in the UI.
                if key == "LoRA" && have_sampler {
                    continue;
                }
                if !data.fields.iter().any(|(name, _)| name == &key) {
                    data.fields.push((key, value));
                    data.used_workflow |= source == "workflow";
                }
            }
            // Empty strings are intentional (notably the negative prompt).
            for (target, fallback) in [
                (&mut data.positive, parsed.positive),
                (&mut data.negative, parsed.negative),
            ] {
                if target.is_none() && fallback.is_some() {
                    *target = fallback;
                    data.used_workflow |= source == "workflow";
                }
            }
            if data.positive.is_some() && data.negative.is_some() {
                data.candidates.clear();
                if data.fields.iter().filter(|(k, _)| *k != "LoRA").count() == 7 {
                    break;
                }
            } else {
                candidates(&graph, &mut data.candidates);
            }
        }
        data.candidates.retain(|s| {
            ![&data.positive, &data.negative]
                .into_iter()
                .flatten()
                .any(|t| t.trim() == s.trim())
        });
        data
    }
}

pub fn read(p: &Path) -> Option<Metadata> {
    let reader = png::Decoder::new(BufReader::new(File::open(p).ok()?))
        .read_info()
        .ok()?;
    let info = reader.info();
    let mut raw = Vec::new();
    let wanted = |key: &str| matches!(key, "prompt" | "workflow");
    for t in &info.uncompressed_latin1_text {
        if wanted(&t.keyword) {
            raw.push((t.keyword.clone(), t.text.clone()));
        }
    }
    for t in &info.utf8_text {
        if wanted(&t.keyword) {
            raw.push((t.keyword.clone(), t.get_text().ok()?));
        }
    }
    for t in &info.compressed_latin1_text {
        if wanted(&t.keyword) {
            raw.push((t.keyword.clone(), t.get_text().ok()?));
        }
    }
    let mut data = Metadata::from_raw(raw);
    if !data.fields.is_empty() || data.positive.is_some() || data.negative.is_some() {
        data.fields
            .push(("图像尺寸", format!("{} × {}", info.width, info.height)));
    }
    Some(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn workflow() -> Value {
        json!({"nodes":[
            {"id":1,"type":"KSampler","widgets_values":[123,"fixed",28,6.5,"euler","normal",1],
             "inputs":[{"name":"positive","link":11},{"name":"negative","link":12},{"name":"model","link":13}]},
            {"id":2,"type":"CLIPTextEncode","widgets_values":["mist"]},
            {"id":"3","type":"CLIPTextEncode","widgets_values":["noise"]},
            {"id":4,"type":"CheckpointLoaderSimple","widgets_values":["base"]}],
            "links":[[11,2,0,1,1,"CONDITIONING"], [12,3,0,1,2,"CONDITIONING"], [13,4,0,1,0,"MODEL"]]})
    }
    #[test]
    fn broken_prompt_falls_back_to_workflow_and_preserves_raw() {
        let raw = vec![
            ("prompt".to_string(), "{".to_string()),
            ("workflow".to_string(), workflow().to_string()),
        ];
        let d = Metadata::from_raw(raw.clone());
        assert!(d.used_workflow);
        assert_eq!(d.raw, raw);
        assert_eq!(d.positive.as_deref(), Some("mist"));
        assert_eq!(d.negative.as_deref(), Some("noise"));
        assert_eq!(d.fields.len(), 7);
        assert!(d.fields.contains(&("Steps", "28".into())));
    }
    #[test]
    fn fills_only_missing_inputs_and_respects_intentional_empty_text() {
        let mut wf = workflow();
        wf["links"][0] =
            json!({"id":11,"origin_id":"2","origin_slot":0,"target_id":1,"target_slot":1});
        let api = json!({"1":{"class_type":"KSampler","inputs":{"seed":0,"negative":""}}});
        let d = Metadata::from_raw(vec![
            ("workflow".into(), wf.to_string()),
            ("prompt".into(), api.to_string()),
        ]);
        assert_eq!(d.negative.as_deref(), Some(""));
        assert_eq!(d.positive.as_deref(), Some("mist"));
        assert!(d.fields.contains(&("Seed", "0".into())));
        assert_eq!(d.fields.len(), 7);
        assert!(d.candidates.is_empty());
    }
    #[test]
    fn ambiguous_candidates_are_deduplicated_and_not_mislabeled() {
        let g = json!({"2":{"class_type":"CLIPTextEncode","inputs":{"text":"mist"}},"3":{"class_type":"Note","inputs":{"text":"private note"}}});
        let wf = json!({"nodes":[{"id":1,"type":"CustomPrompt","widgets_values":["mist", "clouds", "fixed"]},{"id":2,"type":"CLIPTextEncode","mode":2,"widgets_values":["disabled"]}]});
        let d = Metadata::from_raw(vec![
            ("prompt".into(), g.to_string()),
            ("workflow".into(), wf.to_string()),
        ]);
        assert_eq!(d.candidates, ["mist", "clouds"]);
        assert!(d.positive.is_none() && d.negative.is_none());
    }
    #[test]
    fn lora_weights_follow_only_active_connections() {
        let g = json!({
            "k":{"class_type":"KSampler","inputs":{"model":["l",0],"positive":["e",0]}},
            "e":{"class_type":"CLIPTextEncode","inputs":{"clip":["l",1],"text":"mist"}},
            "l":{"class_type":"LoraLoader","inputs":{"lora_name":"style","strength_model":0.5,"strength_clip":-0.25,"model":["off",0]}},
            "off":{"class_type":"LoraLoader","inputs":{"lora_name":"unused","strength_model":0,"strength_clip":1}}
        });
        let d = Metadata::from_raw(vec![("prompt".into(), g.to_string())]);
        assert_eq!(
            d.recipe(),
            "正向提示词: mist\nLoRA: style · 模型 0.5 / CLIP -0.25"
        );
    }
    #[test]
    fn graph_links_and_large_seeds() {
        let g = serde_json::json!({"1":{"class_type":"KSampler","inputs":{"seed":18446744073709551610u64,"positive":["2",0],"negative":["3",0],"model":["5",0]}},"2":{"inputs":{"text":"sunrise"}},"3":{"inputs":{"conditioning":["3",0]}},"4":{"class_type":"SaveImage","inputs":{"images":["6",0]}},"5":{"inputs":{"ckpt_name":"base"}},"6":{"inputs":{"samples":["1",0]}},"7":{"class_type":"KSampler","inputs":{"seed":42}}});
        let mut d = Metadata::default();
        d.parse_graph(&g);
        assert_eq!(d.positive.as_deref(), Some("sunrise"));
        assert!(d.negative.is_none());
        assert_eq!(
            d.fields,
            [
                ("模型", "base".into()),
                ("Seed", "18446744073709551610".into())
            ]
        );
    }
}
