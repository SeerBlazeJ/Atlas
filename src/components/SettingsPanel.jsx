import { useEffect, useState } from "react";
import { useDelayedUnmount } from "../hooks/useDelayedUnmount.js";
import {
  XIcon,
  MoonIcon,
  SunIcon,
  MonitorIcon,
  MessageIcon,
  LayersIcon,
  InfoIcon,
  BellIcon,
  SparklesIcon,
} from "./icons.jsx";

const NumberSetting = ({ label, hint, value, min, max, step, onChange, format }) => (
  <label className="setting-control">
    <span className="setting-heading"><span>{label}</span><strong>{format ? format(value) : value}</strong></span>
    {hint && <small>{hint}</small>}
    <input type="range" min={min} max={max} step={step} value={value} onChange={(e) => onChange(Number(e.target.value))} />
  </label>
);

function PreferenceToggle({ label, description, checked, onChange }) {
  return <label className="preference-toggle"><span><strong>{label}</strong><small>{description}</small></span><input type="checkbox" checked={checked} onChange={(e) => onChange(e.target.checked)} /><i aria-hidden="true" /></label>;
}

/* Visual theme cards: real preference setters with a miniature window preview. */
function ThemeCard({ selected, onClick, label, icon: Icon, preview }) {
  return (
    <button
      type="button"
      className={`theme-card ${selected ? "selected" : ""}`}
      onClick={onClick}
      aria-pressed={selected}
    >
      <span className="theme-preview" data-preview={preview} aria-hidden="true">
        <span className="tp-bar"><i /><i /><i /></span>
        <span className="tp-dot" />
        <span className="tp-lines"><i /><i /></span>
      </span>
      <span className="theme-card-label"><Icon size={13} /> {label}</span>
      {selected && <span className="theme-check"><svg viewBox="0 0 24 24" width="10" height="10" fill="none" stroke="currentColor" strokeWidth="3" strokeLinecap="round" strokeLinejoin="round"><path d="M5 13l4 4L19 7" /></svg></span>}
    </button>
  );
}

const SECTIONS = [
  { id: "appearance", label: "Appearance", icon: SparklesIcon },
  { id: "behavior", label: "Chat behavior", icon: MessageIcon },
  { id: "model", label: "Model & generation", icon: LayersIcon },
  { id: "account", label: "Account", icon: BellIcon },
  { id: "about", label: "About", icon: InfoIcon },
];

export default function SettingsPanel({ open, onClose, settings, onChange, selectedModel, capabilities, account, preferences, onPreferencesChange, onLogout, onOpenReminders }) {
  // Keep the drawer mounted through its CSS exit transition, then unmount.
  const mounted = useDelayedUnmount(open, 360);
  const [section, setSection] = useState("appearance");

  useEffect(() => {
    if (!open) return undefined;
    const onKey = (event) => { if (event.key === "Escape") onClose(); };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);

  if (!mounted) return null;
  const update = (key, value) => onChange((previous) => ({ ...previous, [key]: value }));
  const pref = (key, value) => onPreferencesChange(key, value);
  const thinkingValues = capabilities?.thinking_values || [];
  const hasBooleanToggle = thinkingValues.some((v) => v === true) && thinkingValues.some((v) => v === false);
  const hasLevels = thinkingValues.some((v) => typeof v === "string");
  const canThink = !!capabilities?.thinking && (hasBooleanToggle || hasLevels);
  const modeOptions = ["auto", ...(hasBooleanToggle ? ["enabled", "disabled"] : []), ...thinkingValues.filter((v) => typeof v === "string")];
  const created = account?.created_at ? new Date(account.created_at).toLocaleDateString() : "Local account";
  const current = SECTIONS.find((s) => s.id === section);

  return (
    <div
      className={`settings-backdrop ${open ? "open" : ""}`}
      onMouseDown={(e) => e.target === e.currentTarget && onClose()}
    >
      <section className="settings-console" role="dialog" aria-modal="true" aria-labelledby="settings-title">
        <aside className="settings-nav" aria-label="Settings sections">
          <div className="settings-nav-head">
            <span className="settings-nav-mark">S</span>
            <div><strong>Settings</strong><small>Your Atlas, your rules</small></div>
          </div>
          <nav className="settings-nav-list">
            {SECTIONS.map((s) => (
              <button
                type="button"
                key={s.id}
                className={`settings-nav-item ${section === s.id ? "active" : ""}`}
                onClick={() => setSection(s.id)}
                aria-current={section === s.id ? "true" : undefined}
              >
                <s.icon size={15} />
                <span>{s.label}</span>
              </button>
            ))}
          </nav>
          <div className="settings-nav-foot">
            <button className="settings-signout" onClick={onLogout}>Sign out</button>
          </div>
        </aside>

        <div className="settings-content">
          <header className="settings-content-head">
            <h2 id="settings-title">{current.label}</h2>
            <button className="settings-close" onClick={onClose} aria-label="Close settings"><XIcon size={15} /></button>
          </header>

          <div className="settings-content-body">
            {section === "appearance" && (
              <>
                <div className="settings-section-title">Theme</div>
                <div className="theme-cards" role="group" aria-label="Theme">
                  <ThemeCard label="Dark" icon={MoonIcon} preview="dark" selected={preferences.theme === "dark"} onClick={() => pref("theme", "dark")} />
                  <ThemeCard label="Light" icon={SunIcon} preview="light" selected={preferences.theme === "light"} onClick={() => pref("theme", "light")} />
                  <ThemeCard label="System" icon={MonitorIcon} preview="system" selected={preferences.theme === "system"} onClick={() => pref("theme", "system")} />
                </div>
              </>
            )}

            {section === "behavior" && (
              <>
                <div className="settings-section-title">Conversation</div>
                <PreferenceToggle label="Press Enter to send" description="Send a message with Enter. Use Shift + Enter for a new line." checked={preferences.send_on_enter} onChange={(v) => pref("send_on_enter", v)} />
                <PreferenceToggle label="Auto-send voice transcription" description="Send the recognized speech as soon as transcription finishes." checked={preferences.auto_send_voice} onChange={(v) => pref("auto_send_voice", v)} />
                <PreferenceToggle label="Speak responses" description="Read Atlas responses aloud using the installed local TTS model." checked={preferences.speak_responses} onChange={(v) => pref("speak_responses", v)} />
                <div className="settings-section-title">Personal organizer</div>
                <button className="preference-link" onClick={onOpenReminders}>Open reminders and memory search <span>›</span></button>
              </>
            )}

            {section === "model" && (
              <>
                <div className="settings-model">
                  <span>Selected model</span>
                  <strong>{selectedModel?.name || "No model selected"}</strong>
                </div>
                <div className="settings-section-title">Generation</div>
                <div className="settings-grid">
                  <NumberSetting label="Temperature" hint="Lower is more deterministic; higher is more varied." value={settings.temperature} min={0} max={2} step={0.05} format={(v) => v.toFixed(2)} onChange={(v) => update("temperature", v)} />
                  <NumberSetting label="Top P" hint="Nucleus sampling threshold." value={settings.top_p} min={0.05} max={1} step={0.05} format={(v) => v.toFixed(2)} onChange={(v) => update("top_p", v)} />
                  <NumberSetting label="Top K" hint="Number of candidate tokens sampled from." value={settings.top_k} min={1} max={100} step={1} onChange={(v) => update("top_k", v)} />
                  <NumberSetting label="Min P" hint="Minimum probability threshold; 0 disables this filter." value={settings.min_p} min={0} max={1} step={0.01} format={(v) => v.toFixed(2)} onChange={(v) => update("min_p", v)} />
                  <NumberSetting label="Repeat penalty" hint="Higher values discourage repeated phrases." value={settings.repeat_penalty} min={0.8} max={1.5} step={0.05} format={(v) => v.toFixed(2)} onChange={(v) => update("repeat_penalty", v)} />
                  <NumberSetting label="Context length" hint="Larger context uses more RAM." value={settings.num_ctx} min={2048} max={32768} step={1024} format={(v) => `${(v / 1024).toFixed(0)}K`} onChange={(v) => update("num_ctx", v)} />
                  <NumberSetting label="Maximum output tokens" hint="Upper bound for one response." value={settings.num_predict} min={128} max={8192} step={128} onChange={(v) => update("num_predict", v)} />
                  <NumberSetting label="CPU threads" hint="0 lets Ollama choose automatically." value={settings.num_thread} min={0} max={32} step={1} format={(v) => v === 0 ? "Auto" : String(v)} onChange={(v) => update("num_thread", v)} />
                  <NumberSetting label="Batch size" hint="Higher values can increase RAM usage." value={settings.num_batch} min={16} max={512} step={16} onChange={(v) => update("num_batch", v)} />
                  <NumberSetting label="Maximum agent turns" hint="Caps model/tool rounds per response." value={settings.agent_max_turns} min={2} max={24} step={1} onChange={(v) => update("agent_max_turns", v)} />
                </div>
                {capabilities?.thinking_always && !hasLevels ? (
                  <div className="settings-info">This model always uses its native reasoning mode.</div>
                ) : canThink ? (
                  <label className="setting-control thinking-setting">
                    <span className="setting-heading"><span>Thinking mode</span></span>
                    <select value={settings.thinking_mode} onChange={(e) => update("thinking_mode", e.target.value)}>
                      {modeOptions.map((mode) => <option key={mode} value={mode}>{mode}</option>)}
                    </select>
                  </label>
                ) : (
                  <div className="settings-info">Thinking controls are not advertised for this model.</div>
                )}
                <button className="settings-reset" onClick={() => onChange({ temperature: 0.2, top_p: 0.9, top_k: 40, min_p: 0, repeat_penalty: 1.1, num_ctx: 8192, num_predict: 2048, num_thread: 0, num_batch: 128, seed: -1, agent_max_turns: 12, thinking_mode: "auto" })}>Restore model defaults</button>
              </>
            )}

            {section === "account" && (
              <>
                <div className="account-card">
                  <div className="account-avatar">{(account?.username || "A").slice(0, 1).toUpperCase()}</div>
                  <div>
                    <strong>{account?.username || "Atlas user"}</strong>
                    <small>{account?.user_type === "admin" ? "Administrator" : "Local account"} · Joined {created}</small>
                  </div>
                </div>
                <button className="settings-signout wide" onClick={onLogout}>Sign out of Atlas</button>
              </>
            )}

            {section === "about" && (
              <>
                <div className="about-card">
                  <div className="about-logo">A</div>
                  <div>
                    <strong>Atlas</strong>
                    <small>v1.0 - Beta · Offline-first AI assistant</small>
                    <small>Local data · SurrealDB</small>
                  </div>
                </div>
              </>
            )}
          </div>

          <footer className="settings-content-foot">
            <button className="settings-done" onClick={onClose}>Done</button>
          </footer>
        </div>
      </section>
    </div>
  );
}
