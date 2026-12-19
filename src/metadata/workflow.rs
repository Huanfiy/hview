//! Convert UI nodes into the same keyed input graph as the execution prompt.
//! Widget array positions are understood only for the standard nodes below.
use serde_json::{json, Map, Value};
use std::collections::HashMap;

fn id(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn widgets(kind: &str, values: &Value) -> Map<String, Value> {
    if let Some(named) = values.as_object() {
        return named.clone();
    }
    let Some(values) = values.as_array() else {
        return Map::new();
    };
    let keys: &[&str] = match kind {
        "KSampler" => &[
            "seed",
            "steps",
            "cfg",
            "sampler_name",
            "scheduler",
            "denoise",
        ],
        "KSamplerAdvanced" => &[
            "add_noise",
            "noise_seed",
            "steps",
            "cfg",
            "sampler_name",
            "scheduler",
        ],
        "CheckpointLoaderSimple" => &["ckpt_name"],
        "CheckpointLoader" => &["config_name", "ckpt_name"],
        "UNETLoader" => &["unet_name"],
        "LoraLoader" => &["lora_name", "strength_model", "strength_clip"],
        "LoraLoaderModelOnly" => &["lora_name", "strength_model"],
        "CLIPTextEncode" => &["text"],
        "SeedNode" => &["seed"],
        "PrimitiveNode" | "PrimitiveInt" | "PrimitiveString" | "PrimitiveStringMultiline" => {
            &["value"]
        }
        "CLIPTextEncodeSDXL" => &[
            "width",
            "height",
            "crop_w",
            "crop_h",
            "target_width",
            "target_height",
            "text_g",
            "text_l",
        ],
        "CLIPTextEncodeFlux" => &["clip_l", "t5xxl"],
        _ => &[],
    };
    let mut inputs = Map::new();
    let mut it = values.iter().peekable();
    for &key in keys {
        // The optional post-generation seed action is not a sampler input.
        if key == "steps"
            && matches!(
                it.peek().and_then(|v| v.as_str()),
                Some("fixed" | "increment" | "decrement" | "randomize")
            )
        {
            it.next();
        }
        if let Some(v) = it.next() {
            inputs.insert(key.to_string(), v.clone());
        }
    }
    // Unmapped widget strings are for candidate display, never exact resolution.
    if keys.is_empty() && super::prompt_node(kind) {
        for (i, text) in values.iter().enumerate().filter(|(_, v)| v.is_string()) {
            inputs.insert(format!("candidate_{i}"), text.clone());
        }
    }
    inputs
}

pub(super) fn normalize(workflow: Value) -> Value {
    let Some(nodes) = workflow["nodes"].as_array() else {
        return workflow;
    };
    let mut links = HashMap::new();
    for edge in workflow["links"].as_array().into_iter().flatten() {
        // v0.4 tuples and v1.0 objects both refer to the source output by slot.
        let (key, source, slot) = if edge.is_array() {
            (&edge[0], &edge[1], &edge[2])
        } else {
            (&edge["id"], &edge["origin_id"], &edge["origin_slot"])
        };
        if let (Some(key), Some(source)) = (id(key), id(source)) {
            links.insert(key, json!([source, slot]));
        }
    }
    let mut graph = Map::new();
    for node in nodes {
        let (Some(key), Some(kind)) = (id(&node["id"]), node["type"].as_str()) else {
            continue;
        };
        if matches!(node["mode"].as_u64(), Some(2 | 4)) {
            continue;
        }
        let mut inputs = widgets(kind, &node["widgets_values"]);
        for port in node["inputs"].as_array().into_iter().flatten() {
            let Some(name) = port["name"].as_str() else {
                continue;
            };
            if let Some(edge) = id(&port["link"]) {
                // A connected input supersedes a saved (possibly stale) widget.
                inputs.remove(name);
                if let Some(source) = links.get(&edge) {
                    inputs.insert(name.to_owned(), source.clone());
                }
            }
        }
        graph.insert(key, json!({"class_type":kind,"inputs":inputs}));
    }
    Value::Object(graph)
}
