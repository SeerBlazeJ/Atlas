import { useRef, useEffect, useState } from "react";
import { LogoIcon, MenuIcon, CloudIcon, MonitorIcon, ChevronDownIcon, CheckIcon, SettingsIcon, SearchIcon, XIcon } from "./icons.jsx";

export default function TopBar({ selectedModel, models, onSelectModel, onToggleSidebar, onOpenSettings, msgSearch, onMsgSearch }) {
  const [showSearch, setShowSearch] = useState(false);

  return (
    <div className="topbar">
      <button className="menu-toggle" onClick={onToggleSidebar} aria-label="Toggle sidebar">
        <MenuIcon size={18} />
      </button>

      <div className="topbar-title">
        <LogoIcon size={16} className="topbar-logo" />
        <span>Atlas</span>
      </div>

      <div className="topbar-spacer" />

      <div className={`topbar-search-container ${showSearch ? "active" : ""}`}>
        {showSearch ? (
          <div className="topbar-search-input-wrapper">
            <SearchIcon size={14} className="search-input-icon" />
            <input 
              autoFocus
              type="text" 
              placeholder="Search in conversation..." 
              value={msgSearch}
              onChange={(e) => onMsgSearch(e.target.value)}
              onKeyDown={(e) => e.key === "Escape" && setShowSearch(false)}
            />
            <button onClick={() => { onMsgSearch(""); setShowSearch(false); }}>
              <XIcon size={14} />
            </button>
          </div>
        ) : (
          <button className="topbar-action-btn" onClick={() => setShowSearch(true)} title="Search messages">
            <SearchIcon size={17} />
          </button>
        )}
      </div>

      <ModelSelectorInline models={models} selectedModel={selectedModel} onSelect={onSelectModel} />
      
      <button className="topbar-action-btn" onClick={onOpenSettings} title="Settings">
        <SettingsIcon size={17} />
      </button>
    </div>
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
