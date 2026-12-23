use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// User-controlled Ollama generation settings. Values are clamped at the backend boundary;
/// frontend validation is only a convenience, never a trust boundary.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RuntimeSettings {
    pub temperature: f32,
    pub top_p: f32,
    pub top_k: u32,
    pub min_p: f32,
    pub repeat_penalty: f32,
    pub num_ctx: u32,
    pub num_predict: i32,
    pub num_thread: i32,
    pub num_batch: u32,
    pub seed: i64,
    /// Upper bound for the model's tool-calling turn loop (2–24).
    pub agent_max_turns: u32,
    /// `auto`, boolean modes, or one of the exact model-advertised effort strings.
    pub thinking_mode: String,
}

impl Default for RuntimeSettings {
    fn default() -> Self {
        Self {
            temperature: 0.2,
            top_p: 0.9,
            top_k: 40,
            min_p: 0.0,
            repeat_penalty: 1.1,
            num_ctx: 8192,
            num_predict: 2048,
            num_thread: 0,
            num_batch: 128,
            seed: -1,
            agent_max_turns: 12,
            thinking_mode: "auto".to_string(),
        }
    }
}

impl RuntimeSettings {
    pub fn normalized(mut self) -> Self {
        self.temperature = self.temperature.clamp(0.0, 2.0);
        self.top_p = self.top_p.clamp(0.01, 1.0);
        self.top_k = self.top_k.clamp(1, 200);
        self.min_p = self.min_p.clamp(0.0, 1.0);
        self.repeat_penalty = self.repeat_penalty.clamp(0.5, 2.0);
        self.num_ctx = self.num_ctx.clamp(2048, 32768);
        self.num_predict = self.num_predict.clamp(64, 8192);
        let thinking_mode = self.thinking_mode.trim();
        self.thinking_mode = if thinking_mode.len() <= 32
            && thinking_mode.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            && !thinking_mode.is_empty() {
            thinking_mode.to_string()
        } else {
            "auto".to_string()
        };
        self.num_thread = self.num_thread.clamp(0, 64);
        self.num_batch = self.num_batch.clamp(16, 1024);
        self.seed = self.seed.clamp(-1, 2_147_483_647);
        self.agent_max_turns = self.agent_max_turns.clamp(2, 24);
        self
    }

    pub fn think_value(&self, caps: &ModelCapabilities) -> Option<Value> {
        let s = self.clone().normalized();
        if !caps.thinking || (caps.thinking_always && !caps.thinking_levels) {
            return None;
        }
        let values = &caps.thinking_values;
        let has = |candidate: &Value| values.iter().any(|v| v == candidate);
        match s.thinking_mode.as_str() {
            "enabled" if has(&json!(true)) => Some(json!(true)),
            "disabled" if has(&json!(false)) => Some(json!(false)),
            value if !["auto", "enabled", "disabled"].contains(&value) => {
                let selected = json!(value);
                if has(&selected) { Some(selected) } else { caps.thinking_default.clone() }
            }
            _ => None, // Auto delegates to the exact model default in /api/show.
        }
    }

    pub fn ollama_params(&self, caps: &ModelCapabilities) -> Value {
        let s = self.clone().normalized();
        let mut params = json!({
            "temperature": s.temperature,
            "top_p": s.top_p,
            "top_k": s.top_k,
            "min_p": s.min_p,
            "repeat_penalty": s.repeat_penalty,
            "num_ctx": s.num_ctx,
            "num_predict": s.num_predict,
            "num_thread": s.num_thread,
            "num_batch": s.num_batch,
            "seed": s.seed
        });
        if let Some(think) = s.think_value(caps) {
            params["think"] = think;
        }
        params
    }
}

/// Exact thinking controls advertised by Ollama `/api/show`. Values are booleans for
/// switchable thinking or strings for model-specific effort levels.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThinkingMetadata {
    pub values: Vec<Value>,
    pub default: Option<Value>,
}

/// Capability profile. Prefer API metadata; model-family fallbacks are used only when
/// `/api/show` has no `thinking` metadata (older Ollama/model manifests).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelCapabilities {
    pub thinking: bool,
    pub thinking_always: bool,
    pub thinking_levels: bool,
    pub thinking_values: Vec<Value>,
    pub thinking_default: Option<Value>,
    pub tools: bool,
    pub source: String,
}

impl ModelCapabilities {
    pub fn infer(
        model: &str,
        thinking_metadata: Option<ThinkingMetadata>,
        api_capabilities: Option<&[String]>,
    ) -> Self {
        let lower = model.to_ascii_lowercase();
        if let Some(meta) = thinking_metadata {
            let values = meta.values;
            let has_true = values.iter().any(|v| v == &json!(true));
            let has_false = values.iter().any(|v| v == &json!(false));
            let string_values: Vec<Value> = values.iter().filter(|v| v.is_string()).cloned().collect();
            let thinking = has_true || !string_values.is_empty();
            let always = thinking && !has_false;
            let levels = !string_values.is_empty();
            return Self {
                thinking,
                thinking_always: always,
                thinking_levels: levels,
                thinking_values: values,
                thinking_default: meta.default,
                tools: api_capabilities
                    .map(|caps| caps.iter().any(|c| c.eq_ignore_ascii_case("tools")))
                    .unwrap_or(true),
                source: "ollama_api".into(),
            };
        }

        // Fallbacks for Ollama manifests predating explicit thinking metadata.
        // Only families known to expose an Ollama think control get a toggle.
        let always_patterns = [
            "phi-4-mini-reasoning", "phi4-mini-reasoning", "phi-4-reasoning",
            "deepseek-r1", "mimo-v2.6",
        ];
        let level_model = lower.contains("gpt-oss");
        // Qwen3-family manifests commonly expose the explicit on/off `think` control.
        // Other reasoning families are treated as native/always-on unless `/api/show`
        // advertises exact values; this avoids inventing an unsupported toggle.
        let switchable = ["qwen3", "qwen3.5"]
            .iter().any(|p| lower.contains(p));
        let api_thinking = api_capabilities
            .map(|caps| caps.iter().any(|c| c.eq_ignore_ascii_case("thinking")))
            .unwrap_or(false);
        // Capability metadata means the model can emit reasoning, not that a user-selectable
        // `think` option exists. Only model-specific fallbacks below declare fixed reasoning.
        // Exact `/api/show` thinking.values always wins when present.
        let always = always_patterns.iter().any(|p| lower.contains(p))
            || (lower.contains("lfm2.5") && (lower.contains("thinking") || lower.contains("think")));
        let values = if always {
            vec![json!(true)]
        } else if level_model {
            vec![json!("low"), json!("medium"), json!("high")]
        } else if switchable {
            vec![json!(true), json!(false)]
        } else {
            Vec::new()
        };
        Self {
            thinking: always || switchable || level_model || api_thinking,
            thinking_always: always,
            thinking_levels: level_model,
            thinking_values: values,
            thinking_default: None,
            tools: api_capabilities
                .map(|caps| caps.iter().any(|c| c.eq_ignore_ascii_case("tools")))
                .unwrap_or(true),
            source: "model_family_fallback".into(),
        }
    }

    pub fn from_api(model: &str, response: &Value) -> Self {
        let thinking = response.get("thinking").and_then(|v| v.as_object()).and_then(|obj| {
            let values = obj.get("values")?.as_array()?.clone();
            let values = values.into_iter().filter(|v| v.is_boolean() || v.is_string()).collect();
            Some(ThinkingMetadata { values, default: obj.get("default").cloned() })
        });
        let caps = response.get("capabilities").and_then(Value::as_array).map(|a| {
            a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect::<Vec<_>>()
        });
        Self::infer(model, thinking, caps.as_deref())
    }
}

pub async fn discover_model_capabilities(model: &str) -> ModelCapabilities {
    let host = std::env::var("OLLAMA_HOST").unwrap_or_else(|_| "http://127.0.0.1:11434".to_string());
    let base = if host.starts_with("http://") || host.starts_with("https://") {
        host.trim_end_matches('/').to_string()
    } else {
        format!("http://{}", host.trim_end_matches('/'))
    };
    let response = reqwest::Client::new()
        .post(format!("{base}/api/show"))
        .json(&json!({"model": model}))
        .timeout(std::time::Duration::from_secs(4))
        .send().await;
    match response {
        Ok(response) => match response.json::<Value>().await {
            Ok(value) => ModelCapabilities::from_api(model, &value),
            Err(_) => ModelCapabilities::infer(model, None, None),
        },
        Err(_) => ModelCapabilities::infer(model, None, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_untrusted_runtime_values() {
        let s = RuntimeSettings { temperature: 9.0, top_p: -1.0, top_k: 0, min_p: -1.0, repeat_penalty: 9.0,
            num_ctx: 1, num_predict: 90000, num_thread: 100, num_batch: 1, seed: -2, agent_max_turns: 100, thinking_mode: "bogus".into() }.normalized();
        assert_eq!(s.temperature, 2.0);
        assert_eq!(s.top_p, 0.01);
        assert_eq!(s.top_k, 1);
        assert_eq!(s.min_p, 0.0);
        assert_eq!(s.num_ctx, 2048);
        assert_eq!(s.num_predict, 8192);
        assert_eq!(s.num_thread, 64);
        assert_eq!(s.num_batch, 16);
        assert_eq!(s.seed, -1);
        assert_eq!(s.agent_max_turns, 24);
        assert_eq!(s.thinking_mode, "auto");
    }

    #[test]
    fn thinking_family_profiles_are_conservative() {
        assert!(ModelCapabilities::infer("qwen3.5:4b", None, None).thinking);
        assert!(ModelCapabilities::infer("qwen3:8b", None, None).thinking);
        assert!(ModelCapabilities::infer("deepseek-r1:8b", None, None).thinking);
        // No explicit Ollama thinking metadata or verified fallback profile: do not invent a toggle.
        assert!(!ModelCapabilities::infer("granite4.2:8b", None, None).thinking);
        assert!(!ModelCapabilities::infer("gemma3:4b", None, None).thinking);
        assert!(ModelCapabilities::infer("lfm2.5-thinking:1.2b", None, None).thinking_always);
        let cap_only = ModelCapabilities::infer("model:8b", None, Some(&["thinking".to_string()]));
        assert!(cap_only.thinking);
        assert!(!cap_only.thinking_always);
        assert!(cap_only.thinking_values.is_empty());
        assert!(ModelCapabilities::infer("gpt-oss:20b", None, None).thinking_levels);
    }
    #[test]
    fn uses_exact_ollama_thinking_metadata() {
        let response = json!({"thinking":{"values":[true,false],"default":true},"capabilities":["tools"]});
        let caps = ModelCapabilities::from_api("example:4b", &response);
        assert!(caps.thinking);
        assert!(!caps.thinking_always);
        let settings = RuntimeSettings { thinking_mode: "disabled".into(), ..Default::default() };
        assert_eq!(settings.ollama_params(&caps)["think"], json!(false));

        let levels = ModelCapabilities::from_api("gpt-oss:20b", &json!({"thinking":{"values":["low","medium","high"],"default":"medium"}}));
        assert!(levels.thinking_always);
        assert!(levels.thinking_levels);
        let settings = RuntimeSettings { thinking_mode: "high".into(), ..Default::default() };
        assert_eq!(settings.ollama_params(&levels)["think"], json!("high"));

        let unsupported = ModelCapabilities::from_api("ordinary:7b", &json!({"thinking":{"values":[false],"default":false}}));
        assert!(!unsupported.thinking);
        assert!(settings.ollama_params(&unsupported).get("think").is_none());

        let mandatory = ModelCapabilities::from_api("reasoner:3b", &json!({"thinking":{"values":[true],"default":true}}));
        assert!(mandatory.thinking_always);
        assert!(RuntimeSettings::default().ollama_params(&mandatory).get("think").is_none());

        let named = ModelCapabilities::from_api("effort-model:8b", &json!({"thinking":{"values":["low","medium","high"],"default":"medium"}}));
        assert!(named.thinking_always && named.thinking_levels);
        let named_high = RuntimeSettings { thinking_mode: "high".into(), ..Default::default() };
        assert_eq!(named_high.ollama_params(&named)["think"], json!("high"));
    }

    #[test]
    fn conservative_fallbacks_do_not_invent_boolean_controls() {
        let deepseek = ModelCapabilities::infer("deepseek-r1:8b", None, None);
        assert!(deepseek.thinking_always);
        assert_eq!(deepseek.thinking_values, vec![json!(true)]);
        let qwen = ModelCapabilities::infer("qwen3.5:4b", None, None);
        assert!(!qwen.thinking_always);
        assert_eq!(qwen.thinking_values, vec![json!(true), json!(false)]);
        let normal = ModelCapabilities::infer("llama3.1:8b", None, None);
        assert!(!normal.thinking);
    }

}
