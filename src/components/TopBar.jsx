import { useRef, useEffect, useState } from "react";
import { LogoIcon, MenuIcon, CloudIcon, MonitorIcon, ChevronDownIcon, CheckIcon } from "./icons.jsx";

export default function TopBar({ selectedModel, models, onSelectModel, onToggleSidebar, onOpenSettings }) {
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

      <ModelSelectorInline models={models} selectedModel={selectedModel} onSelect={onSelectModel} />
      <button className="topbar-settings" onClick={onOpenSettings} title="Model settings" aria-label="Model settings">⚙</button>
    </div>
  );
}

function ModelSelectorInline({ models, selectedModel, onSelect }) {
  const [open, setOpen] = useState(false);
  const ref = useRef(null);

  useEffect(() => {
    function outside(e) {
      if (open && ref.current && !ref.current.contains(e.target)) setOpen(false);
    }
    document.addEventListener("mousedown", outside);
    return () => document.removeEventListener("mousedown", outside);
  }, [open]);

  return (
    <div ref={ref} className={`model-selector compact ${open ? "open" : ""}`}>
      <button className="model-trigger compact" onClick={() => setOpen(!open)} aria-expanded={open}>
        {selectedModel?.cloud ? <CloudIcon size={13} className="model-type-icon" /> : <MonitorIcon size={13} className="model-type-icon" />}
        <span className="model-name">{selectedModel ? selectedModel.name : "Select model"}</span>
        <ChevronDownIcon size={11} className="model-chevron" />
      </button>
      <div className="model-dropdown">
        {models.length === 0 && <div className="model-dropdown-empty">No models found</div>}
        {models.map((m) => (
          <div
            key={m.name + m.provider}
            className={`model-option ${selectedModel?.name === m.name && selectedModel?.provider === m.provider ? "selected" : ""}`}
            onClick={() => { onSelect(m); setOpen(false); }}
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
