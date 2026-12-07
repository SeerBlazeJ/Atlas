import { useEffect } from "react";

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

export default function SettingsPanel({ open, onClose, settings, onChange, selectedModel, capabilities, account, preferences, onPreferencesChange, onLogout, onOpenReminders }) {
  useEffect(() => {
    if (!open) return undefined;
    const onKey = (event) => { if (event.key === "Escape") onClose(); };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);

  if (!open) return null;
  const update = (key, value) => onChange((previous) => ({ ...previous, [key]: value }));
  const pref = (key, value) => onPreferencesChange(key, value);
  const thinkingValues = capabilities?.thinking_values || [];
  const hasBooleanToggle = thinkingValues.some((v) => v === true) && thinkingValues.some((v) => v === false);
  const hasLevels = thinkingValues.some((v) => typeof v === "string");
  const canThink = !!capabilities?.thinking && (hasBooleanToggle || hasLevels);
  const modeOptions = ["auto", ...(hasBooleanToggle ? ["enabled", "disabled"] : []), ...thinkingValues.filter((v) => typeof v === "string")];
  const created = account?.created_at ? new Date(account.created_at).toLocaleDateString() : "Local account";

  return (
    <div className="settings-backdrop" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <section className="settings-panel preferences-panel" role="dialog" aria-modal="true" aria-labelledby="settings-title">
        <header className="settings-header"><div><h2 id="settings-title">Settings</h2><p>Personalize your Atlas experience.</p></div><button className="settings-close" onClick={onClose} aria-label="Close settings">×</button></header>
        <section className="preferences-section"><div className="settings-section-title">Account</div><div className="account-card"><div className="account-avatar">{(account?.username || "A").slice(0,1).toUpperCase()}</div><div><strong>{account?.username || "Atlas user"}</strong><small>Local account · Joined {created}</small></div></div></section>
        <section className="preferences-section"><div className="settings-section-title">Appearance</div><div className="theme-options" role="group" aria-label="Theme">
          {[{key:"dark",label:"Dark"},{key:"light",label:"Light"},{key:"system",label:"System"}].map((t)=><button type="button" key={t.key} className={preferences.theme===t.key?"selected":""} onClick={()=>pref("theme",t.key)}>{t.label}</button>)}
        </div></section>
        <section className="preferences-section"><div className="settings-section-title">Chat preferences</div>
          <PreferenceToggle label="Press Enter to send" description="Send a message with Enter. Use Shift + Enter for a new line." checked={preferences.send_on_enter} onChange={(v)=>pref("send_on_enter",v)} />
          <PreferenceToggle label="Auto-send voice transcription" description="Send the recognized speech as soon as transcription finishes." checked={preferences.auto_send_voice} onChange={(v)=>pref("auto_send_voice",v)} />
          <PreferenceToggle label="Speak responses" description="Read Atlas responses aloud using the installed local TTS model." checked={preferences.speak_responses} onChange={(v)=>pref("speak_responses",v)} />
        </section>
        <section className="preferences-section"><div className="settings-section-title">Personal organizer</div><button className="preference-link" onClick={onOpenReminders}>Open reminders and memory search <span>›</span></button></section>
        <section className="preferences-section about-section"><div className="settings-section-title">About</div><div className="about-card"><div className="about-logo">A</div><div><strong>Atlas</strong><small>v0.5.0 - Beta · Offline-first AI assistant</small><small>Local data · SurrealDB</small></div></div></section>
        <details className="advanced-settings"><summary>Advanced model settings</summary>
          <div className="settings-model"><span>Selected model</span><strong>{selectedModel?.name || "No model selected"}</strong><small>{selectedModel?.cloud ? "Remote provider settings may be provider-dependent." : "These values are applied to local Ollama generations."}</small></div>
          <div className="settings-section-title">Generation</div><div className="settings-grid">
            <NumberSetting label="Temperature" hint="Lower is more deterministic; higher is more varied." value={settings.temperature} min={0} max={2} step={0.05} format={(v)=>v.toFixed(2)} onChange={(v)=>update("temperature",v)} />
            <NumberSetting label="Top P" hint="Nucleus sampling threshold." value={settings.top_p} min={0.05} max={1} step={0.05} format={(v)=>v.toFixed(2)} onChange={(v)=>update("top_p",v)} />
            <NumberSetting label="Top K" hint="Number of candidate tokens sampled from." value={settings.top_k} min={1} max={100} step={1} onChange={(v)=>update("top_k",v)} />
            <NumberSetting label="Min P" hint="Minimum probability threshold; 0 disables this filter." value={settings.min_p} min={0} max={1} step={0.01} format={(v)=>v.toFixed(2)} onChange={(v)=>update("min_p",v)} />
            <NumberSetting label="Repeat penalty" hint="Higher values discourage repeated phrases." value={settings.repeat_penalty} min={0.8} max={1.5} step={0.05} format={(v)=>v.toFixed(2)} onChange={(v)=>update("repeat_penalty",v)} />
            <NumberSetting label="Context length" hint="Larger context uses more RAM." value={settings.num_ctx} min={2048} max={32768} step={1024} format={(v)=>`${(v/1024).toFixed(0)}K`} onChange={(v)=>update("num_ctx",v)} />
            <NumberSetting label="Maximum output tokens" hint="Upper bound for one response." value={settings.num_predict} min={128} max={8192} step={128} onChange={(v)=>update("num_predict",v)} />
            <NumberSetting label="CPU threads" hint="0 lets Ollama choose automatically." value={settings.num_thread} min={0} max={32} step={1} format={(v)=>v===0?"Auto":String(v)} onChange={(v)=>update("num_thread",v)} />
            <NumberSetting label="Batch size" hint="Higher values can increase RAM usage." value={settings.num_batch} min={16} max={512} step={16} onChange={(v)=>update("num_batch",v)} />
            <NumberSetting label="Maximum agent turns" hint="Caps model/tool rounds per response." value={settings.agent_max_turns} min={2} max={24} step={1} onChange={(v)=>update("agent_max_turns",v)} />
          </div>
          {capabilities?.thinking_always && !hasLevels ? <div className="settings-info">This model always uses its native reasoning mode.</div> : canThink ? <label className="setting-control thinking-setting"><span className="setting-heading"><span>Thinking mode</span></span><select value={settings.thinking_mode} onChange={(e)=>update("thinking_mode",e.target.value)}>{modeOptions.map((mode)=><option key={mode} value={mode}>{mode}</option>)}</select></label> : <div className="settings-info">Thinking controls are not advertised for this model.</div>}
          <button className="settings-reset" onClick={()=>onChange({temperature:0.2,top_p:0.9,top_k:40,min_p:0,repeat_penalty:1.1,num_ctx:8192,num_predict:2048,num_thread:0,num_batch:128,seed:-1,agent_max_turns:12,thinking_mode:"auto"})}>Restore model defaults</button>
        </details>
        <footer className="settings-account-footer"><button className="settings-signout" onClick={onLogout}>Sign out</button><button className="settings-done" onClick={onClose}>Done</button></footer>
      </section>
    </div>
  );
}
