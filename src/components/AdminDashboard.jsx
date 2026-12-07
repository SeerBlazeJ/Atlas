import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { MarkedText } from "./MarkdownRenderer.jsx";

function formatLogPayload(value) {
  if (typeof value !== "string") return "```json\n" + JSON.stringify(value ?? {}, null, 2) + "\n```";
  try { return "```json\n" + JSON.stringify(JSON.parse(value), null, 2) + "\n```"; }
  catch { return value; }
}

export default function AdminDashboard({ session, onLogout }) {
  const [tab, setTab] = useState("users");
  const [users, setUsers] = useState([]); const [tools, setTools] = useState([]); const [logs, setLogs] = useState({tool_calls:[],research_queries:[]});
  const [error, setError] = useState(""); const [busy, setBusy] = useState(false);
  const token = session.token;
  const load = useCallback(async () => { setError(""); try { if(tab === "users") setUsers(await invoke("admin_list_users",{sessionToken:token})); if(tab === "tools") setTools(await invoke("admin_list_tools",{sessionToken:token})); if(tab === "logs") setLogs(await invoke("admin_system_logs",{sessionToken:token})); } catch(e){setError(typeof e === "string" ? e : e?.message || String(e));} },[tab,token]);
  useEffect(()=>{load()},[load]);
  const suspend = async (u) => { setBusy(true); try { await invoke("admin_set_user_suspended",{id:u.id,suspended:!u.is_suspended,sessionToken:token}); await load(); } catch(e){setError(String(e));} finally{setBusy(false);} };
  const updateTool = async (t,patch) => { setBusy(true); try { await invoke("admin_set_tool_access",{name:t.name,isEnabled:patch.is_enabled ?? t.is_enabled,allowedUserTypes:patch.allowed_user_types ?? t.allowed_user_types,sessionToken:token}); await load(); } catch(e){setError(String(e));} finally{setBusy(false);} };
  return <div className="admin-screen"><header className="admin-header"><div><div className="auth-eyebrow">ATLAS CONTROL PLANE</div><h1>Administrator</h1><p>Signed in as {session.account.username}</p></div><button className="admin-logout" onClick={onLogout}>Log out</button></header><nav className="admin-tabs">{[["users","Users"],["tools","Tool access"],["logs","System logs & reports"]].map(([v,l])=><button className={tab===v?"active":""} key={v} onClick={()=>setTab(v)}>{l}</button>)}</nav>{error && <div className="auth-error admin-error">{error}</div>}{tab==="users" && <section className="admin-section"><div className="section-heading"><h2>User accounts</h2><span>{users.length} registered</span></div>{users.map(u=><article className="admin-row" key={u.id}><div><strong>{u.username}</strong><small>{u.user_type} · Created {u.created_at ? new Date(u.created_at).toLocaleString() : "—"}</small></div><div className="admin-row-actions"><span className={u.is_suspended?"status suspended":"status active"}>{u.is_suspended?"Suspended":"Active"}</span><button disabled={busy} onClick={()=>suspend(u)}>{u.is_suspended?"Activate":"Suspend"}</button></div></article>)}</section>}{tab==="tools" && <section className="admin-section"><div className="section-heading"><h2>Registered tools</h2><span>{tools.length} tools</span></div>{tools.map(t=><article className="admin-row tool-admin-row" key={t.name}><div className="tool-admin-main"><strong>{t.name}</strong><small>{t.tool_info.split("\n").slice(1).join(" ").slice(0,180)}</small><small>{t.is_sudo?"Requires elevated privileges":"Standard privileges"}</small></div><div className="tool-admin-controls"><label><input type="checkbox" checked={t.is_enabled} disabled={busy} onChange={e=>updateTool(t,{is_enabled:e.target.checked})}/> Enabled</label><div className="role-checks">{["user","admin"].map(role=><label key={role}><input type="checkbox" checked={t.allowed_user_types.includes(role)} disabled={busy} onChange={e=>{const roles=e.target.checked?[...t.allowed_user_types,role]:t.allowed_user_types.filter(x=>x!==role);updateTool(t,{allowed_user_types:roles});}}/>{role}</label>)}</div></div></article>)}</section>}{tab==="logs" && <section className="admin-section admin-logs-section">
    <div className="section-heading"><h2>Tool activity</h2><span>{logs.tool_calls.length} recent records</span></div>
    <div className="admin-log-list">{logs.tool_calls.map((l,i)=><details className="log-row log-tile" key={l.id||i}>
      <summary><div className="log-summary-main"><strong>{l.tool_id?.tool_info?.split("\n")[0] || "Tool invocation"}</strong><span className="log-user">{l.user_id?.username || "Unknown user"}</span></div>
      <small>{l.called_at ? new Date(l.called_at).toLocaleString():""} · {l.status}</small></summary>
      <div className="log-detail-content"><h4>Arguments</h4><MarkedText text={formatLogPayload(l.input_args)} />
      {l.output_result && <><h4>Result</h4><MarkedText text={String(l.output_result)} /></>}</div>
    </details>)}</div>
    <div className="section-heading research-log-heading"><h2>Research activity</h2><span>{logs.research_queries.length} recent records</span></div>
    <div className="admin-log-list">{logs.research_queries.map((r,i)=><details className="log-row log-tile" key={r.id||i}>
      <summary><div className="log-summary-main"><strong>{r.query_text || "Research query"}</strong><span className="log-user">{r.user_id?.username || r.chat_id?.user_id?.username || "Unknown user"}</span></div>
      <small>{r.timestamp ? new Date(r.timestamp).toLocaleString():""}</small></summary>
      <div className="log-detail-content">{r.summary && <MarkedText text={String(r.summary)} />}{r.scraped_content && <details className="log-raw-detail"><summary>Show retrieved content</summary><MarkedText text={String(r.scraped_content)} /></details>}</div>
    </details>)}</div>
  </section>}</div>;
}
