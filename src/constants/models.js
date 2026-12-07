export const OPENROUTER_ID_MAP = {
  "InclusionAi": "inclusionai/ling-3.0-tiny:free",
  "Poolside: Laguna S 2.1": "poolside/laguna-s-2.1:free",
  "Poolside: Laguna XS 2.1": "poolside/laguna-xs-2.1:free",
  "Cohere North mini": "cohere/north-mini-code:free",
  "Nvidia Nemotron 3.5 (content safety)": "nvidia/nemotron-3.5-content-safety:free",
  "Nvidia Nemotron 3 Ultra": "nvidia/nemotron-3-ultra-550b-a55b:free",
  "Nvidia Nemotron 3 Nano": "nvidia/nemotron-3-nano-30b-a3b:free",
  "Nvidia Nemotron Nano (9B)": "nvidia/nemotron-nano-9b-v2:free",
  "Nvidia Nemotron 3 Nano Omni": "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free",
  "Nvidia Nemotron 3 Super": "nvidia/nemotron-3-super-120b-a12b:free",
  "Google Gemma 4": "google/gemma-4-31b-it:free",
  "Google Gemma 4 (A4B)": "google/gemma-4-26b-a4b-it:free",
  "OpenAI GPT OSS": "openai/gpt-oss-20b:free",
};

// Thinking controls are model-specific. Backend `/api/show` values take precedence;
// these family hints are fallbacks for older Ollama manifests.
export function getThinkingStatus(modelName, capabilities) {
  if (capabilities?.thinking_always) return "mandatory";
  if (capabilities?.thinking) return "supported";
  if (capabilities && capabilities.thinking === false) return "unsupported";
  const name = (modelName || "").toLowerCase();
  // Keep this offline fallback aligned with Rust ModelCapabilities::infer. Exact Ollama
  // /api/show metadata always takes precedence when it is available.
  if (["qwen3", "qwen3.5"].some((x) => name.includes(x))) return "supported";
  if (["phi-4-mini-reasoning", "phi4-mini-reasoning", "phi-4-reasoning", "deepseek-r1", "mimo-v2.6"].some((x) => name.includes(x)) ||
      ((name.includes("lfm2.5") && /think/.test(name)) || name.includes("lfm3"))) return "mandatory";
  if (name.includes("gpt-oss")) return "supported";
  return "unsupported";
}

export const DEFAULT_RUNTIME_SETTINGS = {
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
  thinking_mode: "auto",
};
