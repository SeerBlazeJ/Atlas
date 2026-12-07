import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { LogoIcon } from "./icons.jsx";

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
  return <div className="auth-screen"><div className="auth-card"><div className="auth-mark"><LogoIcon size={22} /></div><h1>Atlas</h1><p className="auth-subtitle">{mode === "bootstrap" ? "Set up your administrator account" : mode === "signup" ? "Create your account to get started" : "Your offline AI chat companion"}</p><form onSubmit={submit}><input aria-label="Username" placeholder="Username" value={username} onChange={e=>setUsername(e.target.value)} autoComplete="username" required minLength={3} maxLength={30}/><input aria-label="Password" placeholder="Password" type="password" value={password} onChange={e=>setPassword(e.target.value)} autoComplete={mode === "login" ? "current-password" : "new-password"} required minLength={10}/>{mode !== "login" && <input aria-label="Confirm password" placeholder="Confirm password" type="password" value={confirm} onChange={e=>setConfirm(e.target.value)} required minLength={10} />}{error && <div className={error.startsWith("Account created") ? "auth-notice" : "auth-error"}>{error}</div>}<button className="auth-submit" disabled={busy}>{busy ? "Please wait…" : mode === "bootstrap" ? "Create administrator" : mode === "signup" ? "Create account" : "Sign in"}</button></form>{!needsBootstrap && <div className="auth-switch">{mode === "login" ? <>New to Atlas? <button onClick={()=>{setMode("signup");setError("")}}>Create an account</button></> : <>Already have an account? <button onClick={()=>{setMode("login");setError("")}}>Sign in</button></>}</div>}</div></div>;
}
