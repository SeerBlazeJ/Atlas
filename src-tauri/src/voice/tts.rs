use rodio::{buffer::SamplesBuffer, OutputStream, Sink};
use sherpa_onnx::{
    GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsModelConfig,
    OfflineTtsPocketModelConfig, Wave,
};
use std::sync::{mpsc, OnceLock};
use std::thread;
use std::time::Duration;

pub struct VoiceModule {
    tx: mpsc::Sender<String>,
    buffer: String,
    in_think_block: bool,
}

/// Sanitizes incoming text stream so that only clean, spoken text is read aloud by TTS.
/// Strips thinking blocks (<think>...</think>), tool execution markers, code blocks, and markdown symbols.
pub fn sanitize_sentence(sentence: &str) -> String {
    let mut clean = sentence.to_string();

    // 1. Remove only Atlas's explicit stream markers. Do not delete arbitrary prose such as
    // citations like [S1] or Markdown links [text](url).
    for (open, close) in [
        ("[TOOL_CALL]", "[/TOOL_CALL]"),
        ("[TOOL_EXECUTING]", "[/TOOL_EXECUTING]"),
        ("[TOOL_RESULT]", "[/TOOL_RESULT]"),
        ("[FILE_GENERATED]", "[/FILE_GENERATED]"),
        ("[ROUTE]", "[/ROUTE]"),
        ("[STAGE]", "[/STAGE]"),
    ] {
        while let Some(start) = clean.find(open) {
            if let Some(rel_end) = clean[start + open.len()..].find(close) {
                let end = start + open.len() + rel_end + close.len();
                clean.replace_range(start..end, "");
            } else {
                clean.truncate(start);
                break;
            }
        }
    }
    // Legacy marker forms are kept for already-stored chats.
    for prefix in ["[TOOL_CALL:", "[TOOL_EXECUTING:", "[TOOL_RESULT:", "[FILE_GENERATED:", "[ROUTE:", "[STAGE:"] {
        while let Some(start) = clean.find(prefix) {
            if let Some(end) = clean[start..].find(']') {
                clean.replace_range(start..=start + end, "");
            } else {
                clean.truncate(start);
                break;
            }
        }
    }

    // 2. Remove code blocks ```...```
    while let Some(start) = clean.find("```") {
        if let Some(end) = clean[start + 3..].find("```") {
            clean.replace_range(start..=start + 3 + end + 3, "");
        } else {
            clean.truncate(start);
            break;
        }
    }

    // 3. Remove URLs
    let words: Vec<&str> = clean
        .split_whitespace()
        .filter(|w| !w.starts_with("http://") && !w.starts_with("https://"))
        .collect();
    clean = words.join(" ");

    // 4. Strip markdown formatting symbols
    clean = clean
        .replace('*', "")
        .replace('#', "")
        .replace('`', "")
        .replace('_', "")
        .replace('~', "")
        .replace('|', " ")
        .replace('>', "");

    clean.trim().to_string()
}

impl VoiceModule {
    fn global_sender() -> mpsc::Sender<String> {
        static TTS_QUEUE: OnceLock<mpsc::Sender<String>> = OnceLock::new();
        TTS_QUEUE
            .get_or_init(|| {
                let (tx, rx) = mpsc::channel::<String>();
                thread::spawn(move || {
                    // One process-wide speech worker keeps turns ordered and prevents overlapping
                    // audio when a user sends a new message before the previous reply has finished
                    // speaking. Drop the heavy model after a minute of inactivity.
                    let mut playback: Option<(OutputStream, Sink, OfflineTts, GenerationConfig)> = None;
                    loop {
                        let text = match rx.recv_timeout(Duration::from_secs(60)) {
                            Ok(text) => text,
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                if playback
                                    .as_ref()
                                    .map(|(_, sink, _, _)| sink.empty())
                                    .unwrap_or(true)
                                {
                                    playback = None;
                                }
                                continue;
                            }
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        };
                        let clean_text = sanitize_sentence(&text);
                        if clean_text.is_empty() {
                            continue;
                        }

                        if playback.is_none() {
                            let (_stream, stream_handle) = match OutputStream::try_default() {
                                Ok(res) => res,
                                Err(e) => {
                                    eprintln!("TTS Warning: Failed to open audio output device: {}", e);
                                    continue;
                                }
                            };
                            let sink = match Sink::try_new(&stream_handle) {
                                Ok(s) => s,
                                Err(e) => {
                                    eprintln!("TTS Warning: Failed to create rodio sink: {}", e);
                                    continue;
                                }
                            };
                            let model_dir = match crate::voice::resolve_model_dir(
                                "ATLAS_TTS_MODEL_DIR",
                                "sherpa-onnx-pocket-tts-int8-2026-01-26",
                            ) {
                                Some(dir) => dir,
                                None => continue,
                            };
                            let md = model_dir.to_string_lossy();
                            let config = OfflineTtsConfig {
                                model: OfflineTtsModelConfig {
                                    num_threads: 2,
                                    pocket: OfflineTtsPocketModelConfig {
                                        encoder: Some(format!("{md}/encoder.onnx")),
                                        decoder: Some(format!("{md}/decoder.int8.onnx")),
                                        lm_flow: Some(format!("{md}/lm_flow.int8.onnx")),
                                        lm_main: Some(format!("{md}/lm_main.int8.onnx")),
                                        text_conditioner: Some(format!("{md}/text_conditioner.onnx")),
                                        vocab_json: Some(format!("{md}/vocab.json")),
                                        token_scores_json: Some(format!("{md}/token_scores.json")),
                                        ..Default::default()
                                    },
                                    ..Default::default()
                                },
                                ..Default::default()
                            };
                            let tts = match OfflineTts::create(&config) {
                                Some(t) => t,
                                None => {
                                    eprintln!("TTS Warning: Failed to create Sherpa TTS instance");
                                    continue;
                                }
                            };
                            let wave = match Wave::read(&format!("{md}/test_wavs/bria.wav")) {
                                Some(w) => w,
                                None => {
                                    eprintln!("TTS Warning: Reference wave file not found");
                                    continue;
                                }
                            };
                            let gen_config = GenerationConfig {
                                sid: 0,
                                speed: 1.0,
                                reference_audio: Some(wave.samples().to_owned()),
                                reference_sample_rate: wave.sample_rate(),
                                ..Default::default()
                            };
                            playback = Some((_stream, sink, tts, gen_config));
                        }

                        if let Some((_stream, sink, tts, gen_config)) = playback.as_ref() {
                            if let Some(generated_audio) =
                                tts.generate_with_config(&clean_text, gen_config, None::<fn(&[f32], f32) -> bool>)
                            {
                                let sample_rate = generated_audio.sample_rate() as u32;
                                let audio_data = generated_audio.samples().to_vec();
                                sink.append(SamplesBuffer::new(1, sample_rate, audio_data));
                            }
                        }
                    }
                });
                tx
            })
            .clone()
    }

    pub fn new() -> Result<Self, String> {
        if !crate::database::tool_calls::speech_enabled() {
            return Err("TTS is disabled in user preferences".to_string());
        }
        Ok(Self {
            tx: Self::global_sender(),
            buffer: String::new(),
            in_think_block: false,
        })
    }

    pub fn push_text(&mut self, text: &str) {
        let mut incoming = text;

        // Handle <think> tags tracking
        if incoming.contains("<think>") {
            self.in_think_block = true;
            if let Some(idx) = incoming.find("<think>") {
                // Keep text before <think>
                self.buffer.push_str(&incoming[..idx]);
            }
        }

        if self.in_think_block {
            if let Some(idx) = incoming.find("</think>") {
                self.in_think_block = false;
                incoming = &incoming[idx + 8..];
            } else {
                return; // Suppress reasoning text from TTS
            }
        }

        self.buffer.push_str(incoming);

        // Send completed sentences to TTS channel
        while let Some(pos) = self
            .buffer
            .find(|c: char| c == '.' || c == '?' || c == '!' || c == '\n')
        {
            let sentence = self.buffer[..=pos].to_string();
            self.buffer = self.buffer[pos + 1..].to_string();

            let clean = sanitize_sentence(&sentence);
            if !clean.is_empty() {
                let _ = self.tx.send(clean);
            }
        }
    }

    pub fn flush(&mut self) {
        if !self.in_think_block && !self.buffer.is_empty() {
            let clean = sanitize_sentence(&self.buffer);
            if !clean.is_empty() {
                let _ = self.tx.send(clean);
            }
        }
        self.buffer.clear();
        self.in_think_block = false;
    }
}
