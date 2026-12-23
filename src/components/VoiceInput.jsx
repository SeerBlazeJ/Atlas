import { useState, useRef, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { MicIcon } from "./icons.jsx";

export default function VoiceInput({ onTranscription, disabled, addToast }) {
  const [isRecording, setIsRecording] = useState(false);
  const [partialText, setPartialText] = useState("");
  const [micDenied, setMicDenied] = useState(false);
  const audioCtxRef = useRef(null);
  const processorRef = useRef(null);
  const streamRef = useRef(null);
  const unlistenRef = useRef(null);
  const transferErrorShownRef = useRef(false);

  useEffect(() => {
    return () => {
      if (unlistenRef.current) unlistenRef.current();
      void invoke("stop_stream").catch(() => {});
      cleanupRecording();
    };
  }, []);

  const cleanupRecording = () => {
    if (processorRef.current) {
      processorRef.current.disconnect();
      processorRef.current = null;
    }
    if (audioCtxRef.current) {
      audioCtxRef.current.close();
      audioCtxRef.current = null;
    }
    if (streamRef.current) {
      streamRef.current.getTracks().forEach((track) => track.stop());
      streamRef.current = null;
    }
  };

  const startRecording = async () => {
    if (disabled || isRecording) return;
    setPartialText("");
    setMicDenied(false);
    transferErrorShownRef.current = false;

    try {
      if (!navigator.mediaDevices?.getUserMedia) {
        throw new Error("Microphone capture is unavailable in this app window.");
      }
      const stream = await navigator.mediaDevices.getUserMedia({
        audio: {
          channelCount: 1,
          sampleRate: 16000,
        },
      });
      streamRef.current = stream;

      const AudioContext = window.AudioContext || window.webkitAudioContext;
      const audioCtx = new AudioContext({ sampleRate: 16000 });
      audioCtxRef.current = audioCtx;

      const source = audioCtx.createMediaStreamSource(stream);
      const processor = audioCtx.createScriptProcessor(4096, 1, 1);
      processorRef.current = processor;

      const unlisten = await listen("stt-partial-result", (evt) => {
        if (evt.payload) {
          setPartialText(evt.payload);
        }
      });
      unlistenRef.current = unlisten;
      await invoke("start_stream");

      let sendChain = Promise.resolve();
      processor.onaudioprocess = (e) => {
        const inputData = e.inputBuffer.getChannelData(0);
        const samples = Array.from(inputData);
        sendChain = sendChain.then(() =>
          invoke("send_audio_chunk", {
            sampleRate: audioCtx.sampleRate,
            samples,
          })
        ).catch((err) => {
          if (!transferErrorShownRef.current) {
            transferErrorShownRef.current = true;
            console.error("Failed to send voice audio:", err);
            addToast?.(`Voice audio failed: ${String(err)}`);
          }
        });
      };
      processorRef.current._flushAudio = () => sendChain;

      source.connect(processor);
      processor.connect(audioCtx.destination);
      setIsRecording(true);
    } catch (err) {
      console.error("Failed to start voice recording:", err);
      cleanupRecording();
      setIsRecording(false);
      const denied = err?.name === "NotAllowedError" || String(err).toLowerCase().includes("permission denied");
      if (denied) setMicDenied(true);
      addToast?.(denied ? "Microphone access was denied. Allow Atlas microphone access in your desktop privacy settings, then try again." : `Could not start voice input: ${String(err)}`, "error");
    }
  };

  const stopRecording = async () => {
    if (!isRecording) return;
    setIsRecording(false);
    const flushAudio = processorRef.current?._flushAudio;
    cleanupRecording();
    if (flushAudio) await flushAudio();

    if (unlistenRef.current) {
      unlistenRef.current();
      unlistenRef.current = null;
    }

    try {
      const finalText = await invoke("stop_stream");
      const textToUse = (finalText || partialText || "").trim();
      if (textToUse) {
        onTranscription(textToUse);
      } else {
        addToast?.("No speech was recognized. Check the microphone and installed STT model.", "info");
      }
    } catch (err) {
      console.error("Error stopping voice stream:", err);
      addToast?.(`Voice transcription failed: ${String(err)}`);
    } finally {
      setPartialText("");
    }
  };

  const toggleRecording = () => {
    if (isRecording) {
      stopRecording();
    } else {
      startRecording();
    }
  };

  return (
    <div className="voice-input-wrapper">
      {micDenied && !isRecording && <div className="voice-denied" role="alert"><span>Microphone access was denied. Allow it and try again.</span><button type="button" onClick={() => { setMicDenied(false); startRecording(); }}>Retry</button></div>}
      <button
        type="button"
        className={`voice-btn ${isRecording ? "recording" : ""}`}
        onClick={toggleRecording}
        disabled={disabled || micDenied}
        title={isRecording ? "Stop voice input" : "Start voice input (voice-to-voice)"}
        aria-label={isRecording ? "Stop voice input" : "Start voice input"}
      >
        {isRecording ? (
          <div className="recording-pulse">
            <span />
            <span />
            <span />
          </div>
        ) : (
          <MicIcon size={15} />
        )}
      </button>

      {isRecording && (
        <div className="voice-live-badge">
          <span className="live-dot" />
          <span className="live-text">{partialText || "Listening..."}</span>
        </div>
      )}
    </div>
  );
}
