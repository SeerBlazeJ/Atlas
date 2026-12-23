import { useRef, useEffect, useState } from "react";
import { CloudIcon, MonitorIcon, ChevronDownIcon, CheckIcon, SearchIcon, BookIcon, PanelLeftIcon } from "./icons.jsx";

/*
 * StageHeader — the conversation stage's own header: chat title + live status
 * on the left; search, research toggle and model selector on the right.
 * (Settings lives in one place only: the icon rail / account row.)
 */
export default function StageHeader({
  title,
  chatUpdated,
  isStreaming,
  columnOpen,
  onToggleColumn,
  onOpenSearch,
  researchCount = 0,
  researchOpen,
  onToggleResearch,
  selectedModel,
  models,
  onSelectModel,
}) {
  const researchLive = researchCount > 0;
  return (
    <header className="stage-header">
      <button
        type="button"
        className="header-icon-btn"
        onClick={onToggleColumn}
        title={columnOpen ? "Hide chat panel" : "Show chat panel"}
        aria-label={columnOpen ? "Hide chat panel" : "Show chat panel"}
      >
        <PanelLeftIcon size={16} />
      </button>

      <div className="stage-title">
        <strong className="stage-title-text">{title}</strong>
        {chatUpdated && (
          <time className="stage-chat-datetime" dateTime={chatUpdated} title={new Date(chatUpdated).toLocaleString()}>
            {"Updated "}
            {new Date(chatUpdated).toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" })}
            {" · "}
            {new Date(chatUpdated).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" })}
          </time>
        )}
        {isStreaming ? (
          <span className="stage-status live"><span className="live-dot" />Generating…</span>
        ) : (
          <span className="stage-status idle">Ready</span>
        )}
      </div>

      <div className="stage-spacer" />

      {onOpenSearch && (
        <button
          type="button"
          className="header-search"
          onClick={onOpenSearch}
          title="Search chats and actions (Ctrl+K)"
          aria-label="Search chats and actions"
        >
          <SearchIcon size={14} />
          <kbd aria-hidden="true">Ctrl K</kbd>
        </button>
      )}

      {onToggleResearch && (
        <button
          type="button"
          className={`header-icon-btn research-toggle ${researchOpen ? "active" : ""}`}
          onClick={onToggleResearch}
          title={researchOpen ? "Hide research panel" : "Show research panel"}
          aria-label={researchOpen ? "Hide research panel" : "Show research panel"}
          aria-pressed={researchOpen}
        >
          <BookIcon size={16} />
          {!researchOpen && researchLive && <span className="header-badge">{researchCount}</span>}
        </button>
      )}

      <ModelSelectorInline models={models} selectedModel={selectedModel} onSelect={onSelectModel} />
    </header>
  );
}

/* Dropdown stays mounted; the .open class drives an opacity+transform
   transition so both the enter and the exit animate (CSS-only). */
function ModelSelectorInline({ models, selectedModel, onSelect }) {
  const [open, setOpen] = useState(false);
  const ref = useRef(null);

  const close = () => setOpen(false);

  useEffect(() => {
    function outside(e) {
      if (open && ref.current && !ref.current.contains(e.target)) close();
    }
    function onKey(e) {
      if (open && e.key === "Escape") close();
    }
    document.addEventListener("mousedown", outside);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", outside);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  return (
    <div ref={ref} className={`model-selector compact ${open ? "open" : ""}`}>
      <button
        className="model-trigger compact"
        onClick={() => setOpen(!open)}
        aria-expanded={open}
        aria-haspopup="listbox"
      >
        {selectedModel?.cloud ? <CloudIcon size={13} className="model-type-icon" /> : <MonitorIcon size={13} className="model-type-icon" />}
        <span className={`model-dot ${selectedModel?.cloud ? "online" : "local"}`} aria-hidden="true" />
        <span className="model-name">{selectedModel ? selectedModel.name : "Select model"}</span>
        <ChevronDownIcon size={11} className="model-chevron" />
      </button>
      <div className="model-dropdown" role="listbox" aria-label="Available models">
        {models.length === 0 && <div className="model-dropdown-empty">No models found</div>}
        {models.map((m, i) => (
          <div
            key={m.name + m.provider}
            className={`model-option stagger-item ${selectedModel?.name === m.name && selectedModel?.provider === m.provider ? "selected" : ""}`}
            style={{ "--i": i }}
            role="option"
            aria-selected={selectedModel?.name === m.name && selectedModel?.provider === m.provider}
            tabIndex={0}
            onClick={() => { onSelect(m); close(); }}
            onKeyDown={(e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                onSelect(m);
                close();
              }
            }}
          >
            <div className="model-option-info">
              <div className="model-option-name">
                <span className="model-option-name-text">{m.name}</span>
                {m.cloud ? <CloudIcon size={12} className="model-type-icon-sm" /> : <MonitorIcon size={12} className="model-type-icon-sm" />}
                {m.cloud && <span className="model-dot online" />}
              </div>
              <div className="model-option-provider">{m.provider}</div>
            </div>
            <CheckIcon size={14} className="model-option-check" />
          </div>
        ))}
      </div>
    </div>
  );
}
