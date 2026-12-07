use sherpa_onnx::{
    OfflineModelConfig, OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig,
    OnlineRecognizer, OnlineStream,
};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, State};

pub struct AppState {
    pub online_recognizer: Option<OnlineRecognizer>,
    pub stream: Mutex<Option<OnlineStream>>,
    pub audio_buffer: Mutex<Vec<f32>>,
    pub input_sample_rate: Mutex<Option<u32>>,
    pub recording: Mutex<bool>,
}

/// Helper function to load offline STT recognizer on-demand (lazy-loaded to conserve RAM).
fn load_offline_recognizer() -> Option<OfflineRecognizer> {
    let model_dir = match crate::voice::resolve_model_dir(
        "ATLAS_STT_MODEL_DIR",
        "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8",
    ) {
        Some(dir) => dir,
        None => return None,
    };
    let model_dir = model_dir.to_string_lossy().to_string();

    std::panic::catch_unwind(|| {
        let mut offline_config = OfflineRecognizerConfig::default();
        offline_config.model_config = OfflineModelConfig {
            transducer: OfflineTransducerModelConfig {
                encoder: Some(format!("{}/encoder.int8.onnx", model_dir)),
                decoder: Some(format!("{}/decoder.int8.onnx", model_dir)),
                joiner: Some(format!("{}/joiner.int8.onnx", model_dir)),
            },
            tokens: Some(format!("{}/tokens.txt", model_dir)),
            num_threads: 2,
            debug: false,
            provider: Some("cpu".into()),
            model_type: Some("nemo_transducer".into()),
            ..Default::default()
        };
        offline_config.decoding_method = Some("greedy_search".into());
        OfflineRecognizer::create(&offline_config)
    })
    .ok()
    .flatten()
}

pub fn init_state() -> AppState {
    // Keep heavy STT ONNX models unloaded at app startup to maintain a low RAM footprint (~40MB)
    AppState {
        online_recognizer: None,
        stream: Mutex::new(None),
        audio_buffer: Mutex::new(Vec::new()),
        input_sample_rate: Mutex::new(None),
        recording: Mutex::new(false),
    }
}

#[tauri::command]
pub fn start_stream(state: State<'_, AppState>) -> Result<(), String> {
    if let Ok(mut recording) = state.recording.lock() {
        if *recording {
            return Err("Voice recording is already active.".to_string());
        }
        *recording = true;
    }
    if let Ok(mut buf) = state.audio_buffer.lock() {
        buf.clear();
    }
    if let Ok(mut rate) = state.input_sample_rate.lock() {
        *rate = None;
    }

    if let Some(rec) = &state.online_recognizer {
        let mut stream_guard = state.stream.lock().map_err(|e| e.to_string())?;
        let stream = rec.create_stream();
        *stream_guard = Some(stream);
    }
    Ok(())
}

#[tauri::command]
pub fn send_audio_chunk(
    app: AppHandle,
    state: State<'_, AppState>,
    sample_rate: u32,
    samples: Vec<f32>,
) -> Result<(), String> {
    if sample_rate == 0 {
        return Err("Invalid audio sample rate.".to_string());
    }
    if state.recording.lock().map_err(|e| e.to_string()).map(|v| !*v).unwrap_or(true) {
        return Err("Voice recording is not active.".to_string());
    }
    if let Ok(mut rate) = state.input_sample_rate.lock() {
        match *rate {
            None => *rate = Some(sample_rate),
            Some(existing) if existing != sample_rate => {
                return Err("Audio sample rate changed during recording.".to_string());
            }
            _ => {}
        }
    }

    // Accumulate audio samples in buffer
    if let Ok(mut buf) = state.audio_buffer.lock() {
        buf.extend_from_slice(&samples);
    }

    // Process live online stream if an online recognizer is active
    if let Some(rec) = &state.online_recognizer {
        let mut stream_guard = state.stream.lock().map_err(|e| e.to_string())?;
        if let Some(stream) = stream_guard.as_mut() {
            stream.accept_waveform(sample_rate as i32, &samples);
            while rec.is_ready(stream) {
                rec.decode(stream);
            }
            if let Some(result) = rec.get_result(stream) {
                if !result.text.is_empty() {
                    let _ = app.emit("stt-partial-result", result.text);
                }
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn stop_stream(state: State<'_, AppState>) -> Result<String, String> {
    let mut final_text = String::new();
    let was_recording = state.recording.lock().map_err(|e| e.to_string()).map(|v| *v).unwrap_or(false);
    if !was_recording {
        return Err("Voice recording is not active.".to_string());
    }
    if let Ok(mut recording) = state.recording.lock() {
        *recording = false;
    }

    // 1. Try online stream completion if active
    {
        let mut stream_guard = state.stream.lock().map_err(|e| e.to_string())?;
        if let Some(stream) = stream_guard.take() {
            if let Some(rec) = &state.online_recognizer {
                stream.input_finished();
                while rec.is_ready(&stream) {
                    rec.decode(&stream);
                }
                if let Some(res) = rec.get_result(&stream) {
                    final_text = res.text;
                }
            }
        }
    }

    // 2. Process accumulated PCM samples using on-demand lazy-loaded Parakeet offline recognizer
    if final_text.is_empty() {
        let samples = {
            let mut buf = state.audio_buffer.lock().map_err(|e| e.to_string())?;
            std::mem::take(&mut *buf)
        };

        if !samples.is_empty() {
            if let Some(rec) = load_offline_recognizer() {
                let source_rate = state
                    .input_sample_rate
                    .lock()
                    .ok()
                    .and_then(|r| *r)
                    .unwrap_or(16000);
                let samples = if source_rate == 16000 {
                    samples
                } else {
                    resample_linear(&samples, source_rate, 16000)
                };
                let stream = rec.create_stream();
                stream.accept_waveform(16000, &samples);
                rec.decode_multiple_streams(&[&stream]);
                if let Some(result) = stream.get_result() {
                    final_text = result.text;
                }
                // `rec` is dropped here, freeing ONNX model memory back to system RAM!
            } else {
                if let Ok(mut rate) = state.input_sample_rate.lock() {
                    *rate = None;
                }
                return Err(
                    "Speech recognition model is unavailable. Install the configured Sherpa ONNX STT model and try again."
                        .to_string(),
                );
            }
        }
    }

    if let Ok(mut rate) = state.input_sample_rate.lock() {
        *rate = None;
    }
    println!("STT final transcription: {}", final_text);
    Ok(final_text)
}

fn resample_linear(samples: &[f32], source_rate: u32, target_rate: u32) -> Vec<f32> {
    if samples.is_empty() || source_rate == target_rate || source_rate == 0 || target_rate == 0 {
        return samples.to_vec();
    }
    let ratio = target_rate as f64 / source_rate as f64;
    let out_len = ((samples.len() as f64) * ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src_pos = i as f64 / ratio;
        let left = src_pos.floor() as usize;
        let frac = (src_pos - left as f64) as f32;
        if left + 1 < samples.len() {
            out.push(samples[left] * (1.0 - frac) + samples[left + 1] * frac);
        } else {
            out.push(*samples.last().unwrap_or(&0.0));
        }
    }
    out
}
