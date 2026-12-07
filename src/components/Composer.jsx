import { useLayoutEffect } from "react";
import { getThinkingStatus } from "../constants/models.js";
import VoiceInput from "./VoiceInput.jsx";
import { SendIcon, StopIcon } from "./icons.jsx";

export default function Composer({
  input,
  setInput,
  isStreaming,
  selectedModel,
  onSend,
  onStop,
  inputRef,
  thinking,
  onToggleThinking,
  addToast,
  sendOnEnter = true,
  autoSendVoice = false,
}) {
  const handleKey = (e) => {
    // Don't send while an IME (e.g. CJK, Hindi transliteration) is composing text.
    if (e.nativeEvent.isComposing) return;
    if (sendOnEnter && e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      onSend();
    }
  };

  const canSend = input.trim() && !isStreaming && selectedModel;
  const thinkStatus = selectedModel ? getThinkingStatus(selectedModel.name, selectedModel.capabilities) : "supported";
  const isMandatory = thinkStatus === "mandatory";
  const hasEffortLevels = (selectedModel?.capabilities?.thinking_values || []).some((v) => typeof v === "string");
  const canToggleThinking = thinkStatus !== "unsupported" && !isMandatory && !hasEffortLevels;

  useLayoutEffect(() => {
    const textarea = inputRef.current;
    if (!textarea) return;
    textarea.style.height = "auto";
    textarea.style.height = `${Math.min(textarea.scrollHeight, 180)}px`;
  }, [input, inputRef]);

  const handleChange = (e) => setInput(e.target.value);

  const handleVoiceTranscription = (text) => {
    if (!text) return;
    setInput(text);
    if (autoSendVoice) onSend(text);
  };

  return (
    <div className="composer">
      <div className="composer-inner">
        <div className="input-row">
          <textarea
            ref={inputRef}
            placeholder="Message Atlas or ask an agentic task via voice..."
            value={input}
            onChange={handleChange}
            onKeyDown={handleKey}
            rows={1}
          />
          <VoiceInput
            onTranscription={handleVoiceTranscription}
            disabled={isStreaming || !selectedModel}
            addToast={addToast}
          />
          {isStreaming ? (
            <button
              type="button"
              className="send-btn stop"
              onClick={onStop}
              title="Stop generating"
              aria-label="Stop generating"
            >
              <StopIcon size={13} />
            </button>
          ) : (
            <button
              type="button"
              className={`send-btn ${canSend ? "active" : ""}`}
              onClick={() => onSend()}
              disabled={!canSend}
              title="Send message"
              aria-label="Send message"
            >
              <SendIcon size={14} />
            </button>
          )}
        </div>
        <div className="input-meta">
          <div
            className={`thinking-toggle ${canToggleThinking ? "" : "disabled"}`}
            onClick={() => canToggleThinking && onToggleThinking()}
            title={
              isMandatory
                ? "Thinking is required for this model"
                : thinkStatus === "unsupported"
                  ? "Thinking is not supported by this model"
                  : "Toggle thinking mode"
            }
          >
            <div
              className={`toggle-switch ${thinking ? "on" : ""} ${
                isMandatory ? "mandatory" : thinkStatus === "unsupported" ? "unsupported" : ""
              }`}
            >
              <div className="toggle-knob" />
            </div>
            <span className={`thinking-label ${thinking ? "on" : ""}`}>
              Thinking
              {isMandatory && <span className="thinking-badge mandatory">Required</span>}
            </span>
          </div>
        </div>
      </div>
    </div>
  );
}
