import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { LogoIcon, WifiOffIcon, ShieldIcon, SparklesIcon, CheckIcon } from "./icons.jsx";

/*
 * Auth — "The Threshold". An editorial split screen: a brand story panel on
 * the left (why Atlas exists), a focused credential panel on the right.
 * Validation is live and real: same constraints the backend enforces
 * (3–30 chars username, 10+ char password, matching confirmation).
 */
const MIN_PASSWORD = 10;

function passwordStrength(value) {
  const n = value.length;
  if (n === 0) return { level: 0, label: "" };
  if (n < MIN_PASSWORD) return { level: 1, label: `Use at least ${MIN_PASSWORD} characters` };
  if (n < 14) return { level: 2, label: "Good — meets the minimum" };
  return { level: 3, label: "Strong password" };
}

export default function AuthScreen({ onAuthenticated }) {
  const [mode, setMode] = useState("login");
  const [needsBootstrap, setNeedsBootstrap] = useState(false);
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => { invoke("auth_admin_exists").then((exists) => { setNeedsBootstrap(!exists); if (!exists) setMode("bootstrap"); }).catch((e) => setError(String(e))); }, []);
  const submit = async (e) => {
    e.preventDefault(); setError(""); setBusy(true);
    try {
      if (mode === "bootstrap") {
        if (password !== confirm) throw new Error("Passwords do not match");
        await invoke("auth_bootstrap_admin", { username, password });
        const result = await invoke("auth_login", { username, password });
        onAuthenticated(result); return;
      }
      if (mode === "signup") {
        if (password !== confirm) throw new Error("Passwords do not match");
        await invoke("auth_signup", { username, password });
        setMode("login"); setPassword(""); setConfirm("");
        setError("Account created. Sign in to continue."); return;
      }
      const result = await invoke("auth_login", { username, password });
      onAuthenticated(result);
    } catch (err) { setError(typeof err === "string" ? err : err?.message || String(err)); }
    finally { setBusy(false); }
  };

  const strength = passwordStrength(password);
  const showConfirm = mode !== "login";
  const mismatch = showConfirm && confirm.length > 0 && confirm !== password;
  const eyebrow = mode === "bootstrap"
    ? "First run"
    : mode === "signup"
      ? "Get started"
      : (() => { const h = new Date().getHours(); return h < 12 ? "Good morning" : h < 18 ? "Good afternoon" : "Good evening"; })();
  const title = mode === "bootstrap" ? "Set up your administrator account" : mode === "signup" ? "Create your account" : "Welcome back";
  const sub = mode === "bootstrap"
    ? "Atlas is fresh out of the box. Create the administrator account — everything stays on this machine."
    : mode === "signup"
      ? "One local account, no servers involved. Your chats and memories will belong to you alone."
      : "Sign in to pick up your conversations, reminders, and memories where you left them.";

  return (
    <div className="auth-screen">
      <div className="auth-hero">
        <div className="auth-hero-brand">
          <span className="auth-hero-logo"><LogoIcon size={22} /></span>
          <span>Atlas</span>
        </div>
        <div className="auth-hero-body">
          <h1 className="auth-hero-title">Your quiet, tireless thinking partner.</h1>
          <p className="auth-hero-sub">
            An offline-first AI workspace that reads, writes, searches the web, and remembers —
            while your data never leaves this machine.
          </p>
          <ul className="auth-hero-points">
            <li>
              <span className="point-icon"><WifiOffIcon size={16} /></span>
              <div><strong>Runs fully offline</strong><small>Local models through Ollama. No account servers, no telemetry.</small></div>
            </li>
            <li>
              <span className="point-icon"><ShieldIcon size={16} /></span>
              <div><strong>Private by design</strong><small>Chats and memories live in your local database, under your control.</small></div>
            </li>
            <li>
              <span className="point-icon"><SparklesIcon size={16} /></span>
              <div><strong>Agentic by default</strong><small>Documents, research, and shell tools — every step visible in the trace.</small></div>
            </li>
          </ul>
        </div>
        <div className="auth-hero-foot">
          <span>v1.0 · Beta</span>
          <span>Local account system</span>
        </div>
      </div>

      <div className="auth-panel">
        <div className="auth-card">
          <div className="auth-eyebrow">{eyebrow}</div>
          <h2 className="auth-title">{title}</h2>
          <p className="auth-sub">{sub}</p>
          <form onSubmit={submit}>
            <label className="auth-field">
              <span>Username</span>
              <input
                aria-label="Username"
                placeholder="e.g. alex"
                value={username}
                onChange={(e) => setUsername(e.target.value)}
                autoComplete="username"
                required
                minLength={3}
                maxLength={30}
              />
            </label>
            <label className="auth-field">
              <span>Password</span>
              <input
                aria-label="Password"
                placeholder="At least 10 characters"
                type="password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                autoComplete={mode === "login" ? "current-password" : "new-password"}
                required
                minLength={MIN_PASSWORD}
              />
              {strength.level > 0 && (
                <span className={`auth-meter level-${strength.level}`} aria-live="polite">
                  <i /><i /><i />
                  <em>{strength.label}</em>
                </span>
              )}
            </label>
            {showConfirm && (
              <label className="auth-field">
                <span>Confirm password</span>
                <input
                  aria-label="Confirm password"
                  placeholder="Repeat the password"
                  type="password"
                  value={confirm}
                  onChange={(e) => setConfirm(e.target.value)}
                  required
                  minLength={MIN_PASSWORD}
                />
                {mismatch && <small className="auth-warn">Passwords don't match yet.</small>}
                {!mismatch && confirm.length > 0 && (
                  <small className="auth-ok"><CheckIcon size={11} /> Matches</small>
                )}
              </label>
            )}
            {error && <div className={error.startsWith("Account created") ? "auth-notice" : "auth-error"}>{error}</div>}
            <button className="auth-submit" disabled={busy} aria-busy={busy}>
              {busy && <span className="btn-spinner" aria-hidden="true" />}
              {busy ? "Please wait…" : mode === "bootstrap" ? "Create administrator" : mode === "signup" ? "Create account" : "Sign in"}
            </button>
          </form>
          {!needsBootstrap && (
            <div className="auth-switch">
              {mode === "login"
                ? <>New to Atlas? <button onClick={() => { setMode("signup"); setError(""); }}>Create an account</button></>
                : <>Already have an account? <button onClick={() => { setMode("login"); setError(""); }}>Sign in</button></>}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
