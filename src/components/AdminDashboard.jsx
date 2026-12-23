import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { MarkedText } from "./MarkdownRenderer.jsx";
import {
  SearchIcon,
  UsersIcon,
  WrenchIcon,
  TerminalIcon,
  RefreshIcon,
  LogoIcon,
} from "./icons.jsx";

function formatLogPayload(value) {
  if (typeof value !== "string") return "```json\n" + JSON.stringify(value ?? {}, null, 2) + "\n```";
  try { return "```json\n" + JSON.stringify(JSON.parse(value), null, 2) + "\n```"; }
  catch { return value; }
}

const timeGreeting = () => {
  const h = new Date().getHours();
  return h < 12 ? "Good morning" : h < 18 ? "Good afternoon" : "Good evening";
};

/* ---------- Shared toolbar (search + chips) ---------- */

function AdminToolbar({ query, onQuery, placeholder, chips = [], filter, onFilter, extra = null }) {
  return (
    <div className="admin-toolbar">
      <div className="admin-search">
        <SearchIcon size={13} />
        <input
          value={query}
          onChange={(e) => onQuery(e.target.value)}
          placeholder={placeholder}
          aria-label={placeholder}
        />
      </div>
      {chips.length > 0 && (
        <div className="admin-chips" role="group" aria-label="Filter">
          {chips.map(([value, label]) => (
            <button
              type="button"
              key={value}
              className={`chip ${filter === value ? "active" : ""}`}
              aria-pressed={filter === value}
              onClick={() => onFilter(value)}
            >
              {label}
            </button>
          ))}
        </div>
      )}
      {extra}
    </div>
  );
}

function SortHeader({ label, colKey, sort, onSort }) {
  const active = sort.key === colKey;
  return (
    <th aria-sort={active ? (sort.dir === "asc" ? "ascending" : "descending") : "none"}>
      <button type="button" className={`th-sort ${active ? "sorted" : ""}`} onClick={() => onSort(colKey)}>
        {label}
        <span className={`sort-arrow ${active && sort.dir === "asc" ? "asc" : ""}`} aria-hidden="true" />
      </button>
    </th>
  );
}

const stamp = (v) => (v ? new Date(v).getTime() : 0);

export default function AdminDashboard({ session, onLogout }) {
  const [tab, setTab] = useState("users");
  const [users, setUsers] = useState([]); const [tools, setTools] = useState([]); const [servers, setServers] = useState([]);
  const [logs, setLogs] = useState({tool_calls:[],research_queries:[]});
  const [error, setError] = useState(""); const [notice, setNotice] = useState(""); const [busy, setBusy] = useState(false);
  const [selectedAclUser, setSelectedAclUser] = useState(""); const [userOverrides, setUserOverrides] = useState({});
  const [mcpTestResults, setMcpTestResults] = useState({});
  const [serverForm, setServerForm] = useState({ id: null, name: "", transport: "http", endpoint: "", command: "", argsJson: "[]", headersJson: "", envJson: "", enabled: true });
  const token = session.token;

  // ---- Users: search + status filter + sortable columns ----
  const [userQuery, setUserQuery] = useState("");
  const [userFilter, setUserFilter] = useState("all");
  const [userSort, setUserSort] = useState({ key: "created_at", dir: "desc" });
  const onUserSort = (key) =>
    setUserSort((s) => (s.key === key ? { key, dir: s.dir === "asc" ? "desc" : "asc" } : { key, dir: key === "created_at" ? "desc" : "asc" }));
  const shownUsers = useMemo(() => {
    const q = userQuery.trim().toLowerCase();
    let list = users.filter((u) => !q || String(u.username || "").toLowerCase().includes(q));
    if (userFilter === "active") list = list.filter((u) => !u.is_suspended);
    if (userFilter === "suspended") list = list.filter((u) => u.is_suspended);
    const dir = userSort.dir === "asc" ? 1 : -1;
    return [...list].sort((a, b) => {
      switch (userSort.key) {
        case "username": return dir * String(a.username || "").localeCompare(String(b.username || ""));
        case "user_type": return dir * String(a.user_type || "").localeCompare(String(b.user_type || ""));
        case "status": return dir * ((a.is_suspended ? 1 : 0) - (b.is_suspended ? 1 : 0));
        case "created_at": default: return dir * (stamp(a.created_at) - stamp(b.created_at));
      }
    });
  }, [users, userQuery, userFilter, userSort]);

  // ---- Tools: search + enabled filter + name sort ----
  const [toolQuery, setToolQuery] = useState("");
  const [toolFilter, setToolFilter] = useState("all");
  const [toolSort, setToolSort] = useState("az");
  const shownTools = useMemo(() => {
    const q = toolQuery.trim().toLowerCase();
    let list = tools.filter((t) => !q || String(t.display_name || t.name || "").toLowerCase().includes(q) || String(t.tool_info || "").toLowerCase().includes(q));
    if (toolFilter === "enabled") list = list.filter((t) => t.is_enabled);
    if (toolFilter === "disabled") list = list.filter((t) => !t.is_enabled);
    const dir = toolSort === "za" ? -1 : 1;
    return [...list].sort((a, b) => dir * String(a.display_name || a.name || "").localeCompare(String(b.display_name || b.name || "")));
  }, [tools, toolQuery, toolFilter, toolSort]);

  // ---- Logs: search + status filter + newest/oldest ----
  const [logQuery, setLogQuery] = useState("");
  const [logFilter, setLogFilter] = useState("all");
  const [logOrder, setLogOrder] = useState("desc");
  const filterLogs = (list, pickText, pickStatus) => {
    const q = logQuery.trim().toLowerCase();
    let out = list.filter((l) => !q || pickText(l).toLowerCase().includes(q));
    if (pickStatus && logFilter !== "all") {
      out = out.filter((l) => (logFilter === "failed" ? String(pickStatus(l)).toLowerCase() === "failed" : String(pickStatus(l)).toLowerCase() !== "failed"));
    }
    return out;
  };
  const shownToolCalls = useMemo(
    () => filterLogs(logs.tool_calls, (l) => `${l.user_id?.username || ""} ${l.tool_id?.tool_info || ""} ${l.status || ""}`, (l) => l.status || "done").sort((a, b) => (logOrder === "asc" ? 1 : -1) * (stamp(a.called_at) - stamp(b.called_at))),
    // eslint-disable-line react-hooks/exhaustive-deps
    [logs.tool_calls, logQuery, logFilter, logOrder]
  );
  const shownResearch = useMemo(
    () => filterLogs(logs.research_queries, (r) => `${r.user_id?.username || r.chat_id?.user_id?.username || ""} ${r.query_text || ""}`),
    // eslint-disable-line react-hooks/exhaustive-deps
    [logs.research_queries, logQuery]
  ).sort((a, b) => (logOrder === "asc" ? 1 : -1) * (stamp(a.timestamp) - stamp(b.timestamp)));

  const logStats = useMemo(() => {
    const total = logs.tool_calls.length;
    const failed = logs.tool_calls.filter((l) => String(l.status || "").toLowerCase() === "failed").length;
    return { total, failed, completed: total - failed };
  }, [logs.tool_calls]);

  const load = useCallback(async () => {
    setError("");
    try {
      if (tab === "users") setUsers(await invoke("admin_list_users", { sessionToken: token }));
      if (tab === "tools") {
        const [nextTools, nextUsers] = await Promise.all([
          invoke("admin_list_tools", { sessionToken: token }),
          invoke("admin_list_users", { sessionToken: token }),
        ]);
        setTools(nextTools); setUsers(nextUsers);
        const userId = selectedAclUser || nextUsers[0]?.id || "";
        if (userId) {
          if (!selectedAclUser) setSelectedAclUser(userId);
          const permissions = await invoke("admin_list_user_tool_access", { userId, sessionToken: token });
          setUserOverrides(Object.fromEntries(permissions.map((p) => [p.tool_name, p.allowed])));
        } else setUserOverrides({});
      }
      if (tab === "mcp") setServers(await invoke("admin_list_mcp_servers", { sessionToken: token }));
      if (tab === "logs") setLogs(await invoke("admin_system_logs", { sessionToken: token }));
    } catch (e) { setError(typeof e === "string" ? e : e?.message || String(e)); }
  }, [tab, token, selectedAclUser]);
  useEffect(() => { load(); }, [load]);
  const suspend = async (u) => { setBusy(true); try { await invoke("admin_set_user_suspended", { id: u.id, suspended: !u.is_suspended, sessionToken: token }); await load(); } catch (e) { setError(String(e)); } finally { setBusy(false); } };
  const updateTool = async (t, patch) => { setBusy(true); try { await invoke("admin_set_tool_access", { name: t.name, isEnabled: patch.is_enabled ?? t.is_enabled, allowedUserTypes: patch.allowed_user_types ?? t.allowed_user_types, sessionToken: token }); await load(); } catch (e) { setError(String(e)); } finally { setBusy(false); } };
  const updateUserTool = async (tool, value) => {
    if (!selectedAclUser) return;
    const allowed = value === "inherit" ? null : value === "allow";
    setBusy(true);
    try {
      await invoke("admin_set_user_tool_access", { userId: selectedAclUser, toolName: tool.name, allowed, sessionToken: token });
      setUserOverrides((current) => { const next = { ...current }; if (allowed === null) delete next[tool.name]; else next[tool.name] = allowed; return next; });
    } catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  };
  const resetServerForm = () => setServerForm({ id: null, name: "", transport: "http", endpoint: "", command: "", argsJson: "[]", headersJson: "", envJson: "", enabled: true });
  const editServer = (server) => setServerForm({ id: server.id, name: server.name, transport: server.transport, endpoint: server.endpoint || "", command: server.command || "", argsJson: server.args_json || "[]", headersJson: "", envJson: "", enabled: server.enabled });
  const saveServer = async (e) => {
    e.preventDefault(); setBusy(true); setError(""); setNotice("");
    try {
      const saved = await invoke("admin_save_mcp_server", { input: {
        id: serverForm.id, name: serverForm.name, transport: serverForm.transport,
        endpoint: serverForm.transport === "http" ? serverForm.endpoint : null,
        command: serverForm.transport === "stdio" ? serverForm.command : null,
        argsJson: serverForm.argsJson || "[]", headersJson: serverForm.headersJson || null,
        envJson: serverForm.envJson || null, enabled: serverForm.enabled,
      }, sessionToken: token });
      setNotice(`Saved ${saved.name}. Test the connection to discover its tools.`);
      setServers(await invoke("admin_list_mcp_servers", { sessionToken: token }));
      setServerForm((current) => ({ ...current, id: saved.id }));
    } catch (e) { setError(typeof e === "string" ? e : e?.message || String(e)); }
    finally { setBusy(false); }
  };
  const testServer = async (server) => {
    setBusy(true); setError(""); setNotice("");
    try {
      const result = await invoke("admin_test_mcp_server", { id: server.id, sessionToken: token });
      setMcpTestResults((current) => ({ ...current, [server.id]: result }));
      setNotice(`Connected to ${result.server_name}. Discovered ${result.tool_count} tool(s).`);
      setServers(await invoke("admin_list_mcp_servers", { sessionToken: token }));
      if (tab === "tools") await load();
    } catch (e) { setError(typeof e === "string" ? e : e?.message || String(e)); }
    finally { setBusy(false); }
  };
  const deleteServer = async (server) => {
    if (!window.confirm(`Remove MCP server “${server.name}”? Its tools will be deactivated.`)) return;
    setBusy(true);
    try { await invoke("admin_delete_mcp_server", { id: server.id, sessionToken: token }); setServers(await invoke("admin_list_mcp_servers", { sessionToken: token })); if (serverForm.id === server.id) resetServerForm(); }
    catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  };

  const NAV = [
    { id: "users", label: "Users", icon: UsersIcon, count: users.length },
    { id: "tools", label: "Tool access", icon: WrenchIcon, count: tools.length },
    { id: "mcp", label: "MCP servers", icon: WrenchIcon, count: servers.length },
    { id: "logs", label: "System logs", icon: TerminalIcon, count: logs.tool_calls.length + logs.research_queries.length },
  ];
  const TAB_META = {
    users: { title: "User accounts", desc: "Who can sign in, and what they can do." },
    tools: { title: "Tool access", desc: "Control role defaults and per-user exceptions for every tool." },
    mcp: { title: "MCP server connections", desc: "Connect external tool providers and refresh their on-demand tool catalogue." },
    logs: { title: "System logs & reports", desc: "Every agentic action, auditable end to end." },
  };

  return (
    <div className="console">
      <aside className="console-nav">
        <div className="console-brand">
          <span className="console-mark"><LogoIcon size={18} /></span>
          <div className="console-brand-text">
            <strong>Atlas</strong>
            <small>Control plane</small>
          </div>
        </div>
        <nav className="console-nav-list" aria-label="Admin sections">
          {NAV.map((item) => (
            <button
              type="button"
              key={item.id}
              className={`console-nav-item ${tab === item.id ? "active" : ""}`}
              onClick={() => setTab(item.id)}
              aria-current={tab === item.id ? "true" : undefined}
            >
              <item.icon size={16} />
              <span>{item.label}</span>
              <em className="console-count">{item.count}</em>
            </button>
          ))}
        </nav>
        <div className="console-foot">
          <div className="console-user">
            <span className="console-avatar">{(session.account.username || "A").slice(0, 1).toUpperCase()}</span>
            <div className="console-user-meta">
              <strong>{session.account.username}</strong>
              <small>Administrator</small>
            </div>
          </div>
          <button className="console-logout" onClick={onLogout}>Log out</button>
        </div>
      </aside>

      <main className="console-main">
        <header className="console-head">
          <div>
            <div className="auth-eyebrow">{timeGreeting()}, {session.account.username}</div>
            <h1>{TAB_META[tab].title}</h1>
            <p>{TAB_META[tab].desc}</p>
          </div>
          <button
            type="button"
            className="console-refresh"
            onClick={load}
            title="Refresh data"
            aria-label="Refresh data"
            disabled={busy}
          >
            <RefreshIcon size={15} className={busy ? "spinning" : ""} />
          </button>
        </header>

        {error && <div className="auth-error admin-error">{error}</div>}
        {notice && <div className="admin-notice">{notice}</div>}

        {tab === "users" && (
          <section className="admin-section">
            <AdminToolbar
              query={userQuery} onQuery={setUserQuery} placeholder="Search users by name…"
              chips={[["all", "All"], ["active", "Active"], ["suspended", "Suspended"]]}
              filter={userFilter} onFilter={setUserFilter}
            />
            <div className="admin-table-wrap">
              <table className="admin-table">
                <thead><tr>
                  <SortHeader label="User" colKey="username" sort={userSort} onSort={onUserSort} />
                  <SortHeader label="Role" colKey="user_type" sort={userSort} onSort={onUserSort} />
                  <SortHeader label="Created" colKey="created_at" sort={userSort} onSort={onUserSort} />
                  <SortHeader label="Status" colKey="status" sort={userSort} onSort={onUserSort} />
                  <th className="th-actions"><span className="visually-hidden">Actions</span></th>
                </tr></thead>
                <tbody>
                  {shownUsers.map((u, i) => (
                    <tr key={u.id} style={{"--i": i}}>
                      <td><strong>{u.username}</strong></td>
                      <td><span className={`role-chip ${u.user_type === "admin" ? "" : "muted"}`}>{u.user_type}</span></td>
                      <td className="td-muted">{u.created_at ? new Date(u.created_at).toLocaleString() : "—"}</td>
                      <td><span className={u.is_suspended ? "status suspended" : "status active"}>{u.is_suspended ? "Suspended" : "Active"}</span></td>
                      <td className="td-actions"><button disabled={busy} onClick={() => suspend(u)}>{u.is_suspended ? "Activate" : "Suspend"}</button></td>
                    </tr>
                  ))}
                  {shownUsers.length === 0 && <tr className="empty-row"><td colSpan={5}>No users match this search or filter.</td></tr>}
                </tbody>
              </table>
            </div>
          </section>
        )}

        {tab === "tools" && (
          <section className="admin-section">
            <div className="admin-toolbar admin-acl-toolbar">
              <label className="planner-field admin-user-picker"><span>Per-user overrides</span>
                <select value={selectedAclUser} onChange={async (e) => {
                  const userId = e.target.value; setSelectedAclUser(userId);
                  try { const permissions = userId ? await invoke("admin_list_user_tool_access", { userId, sessionToken: token }) : []; setUserOverrides(Object.fromEntries(permissions.map((p) => [p.tool_name, p.allowed]))); }
                  catch (error) { setError(String(error)); }
                }}>
                  {users.map((user) => <option key={user.id} value={user.id}>{user.username}</option>)}
                </select>
              </label>
              <small>Inherit uses the role policy. Allow/Deny overrides it for this account; global disable always wins.</small>
            </div>
            <AdminToolbar
              query={toolQuery} onQuery={setToolQuery} placeholder="Search tools by name or description…"
              chips={[["all", "All"], ["enabled", "Enabled"], ["disabled", "Disabled"]]}
              filter={toolFilter} onFilter={setToolFilter}
              extra={
                <div className="admin-chips" role="group" aria-label="Sort">
                  <button type="button" className={`chip ${toolSort === "az" ? "active" : ""}`} aria-pressed={toolSort === "az"} onClick={() => setToolSort("az")}>A–Z</button>
                  <button type="button" className={`chip ${toolSort === "za" ? "active" : ""}`} aria-pressed={toolSort === "za"} onClick={() => setToolSort("za")}>Z–A</button>
                </div>
              }
            />
            <div className="tool-grid">
              {shownTools.map((t, i) => (
                <article className="tool-card" key={t.name} style={{"--i": i}}>
                  <div className="tool-card-head">
                    <span className="tool-card-icon"><WrenchIcon size={15} /></span>
                    <div className="tool-card-name">
                      <strong title={t.name}>{t.display_name || t.name}</strong>
                      <span className={`role-chip ${t.is_sudo ? "" : "muted"}`}>{t.is_sudo ? "Elevated" : "Standard"}</span>
                    </div>
                    <label className="tool-switch" title={t.is_enabled ? "Enabled for allowed roles" : "Disabled for everyone"}>
                      <input
                        type="checkbox"
                        checked={t.is_enabled}
                        disabled={busy}
                        onChange={(e) => updateTool(t, { is_enabled: e.target.checked })}
                        aria-label={`${t.is_enabled ? "Disable" : "Enable"} tool ${t.name}`}
                      />
                      <i aria-hidden="true" />
                    </label>
                  </div>
                  <p className="tool-card-desc">{t.tool_info.split("\n").slice(t.source === "mcp" ? 3 : 1).join(" ").trim() || "No description provided."}</p>
                  <div className="tool-card-roles">
                    <small>Allowed roles (default)</small>
                    <div className="role-chips">
                      {["user", "admin"].map((role) => (
                        <label key={role} className={`role-pill ${t.allowed_user_types.includes(role) ? "on" : ""}`}>
                          <input
                            type="checkbox"
                            checked={t.allowed_user_types.includes(role)}
                            disabled={busy}
                            onChange={(e) => {
                              const roles = e.target.checked ? [...t.allowed_user_types, role] : t.allowed_user_types.filter((x) => x !== role);
                              updateTool(t, { allowed_user_types: roles });
                            }}
                          />
                          {role}
                        </label>
                      ))}
                    </div>
                  </div>
                  {selectedAclUser && <label className="tool-user-override"><small>Selected user override</small>
                    <select value={userOverrides[t.name] === undefined ? "inherit" : userOverrides[t.name] ? "allow" : "deny"} disabled={busy || !t.is_enabled || !t.active} onChange={(e) => updateUserTool(t, e.target.value)}>
                      <option value="inherit">Inherit role default</option><option value="allow">Allow this user</option><option value="deny">Deny this user</option>
                    </select>
                  </label>}
                  {t.source === "mcp" && !t.active && <small className="tool-inactive-note">Not reported by the server's latest refresh</small>}
                </article>
              ))}
              {shownTools.length === 0 && <div className="planner-empty">No tools match this search or filter.</div>}
            </div>
          </section>
        )}

        {tab === "mcp" && (
          <section className="admin-section mcp-admin-section">
            <div className="mcp-intro">
              <h2>External MCP servers</h2>
              <p>Built-in Atlas tools stay direct. External MCP tool schemas are cached and retrieved only when the agent searches for a relevant capability, keeping the prompt small.</p>
              <p className="mcp-security-note">HTTP headers and stdio environment values are stored in Atlas's local database. Use trusted servers only.</p>
            </div>
            <form className="mcp-server-form" onSubmit={saveServer}>
              <div className="mcp-form-heading"><h3>{serverForm.id ? "Edit server" : "Connect a server"}</h3>{serverForm.id && <button type="button" className="chip" onClick={resetServerForm}>New server</button>}</div>
              <div className="mcp-form-grid">
                <label className="planner-field"><span>Server name</span><input value={serverForm.name} onChange={(e) => setServerForm({ ...serverForm, name: e.target.value })} placeholder="e.g. GitHub MCP" required maxLength={80} /></label>
                <label className="planner-field"><span>Transport</span><select value={serverForm.transport} onChange={(e) => setServerForm({ ...serverForm, transport: e.target.value })}><option value="http">HTTP / Streamable HTTP</option><option value="stdio">Local process (stdio)</option></select></label>
                {serverForm.transport === "http" ? <label className="planner-field mcp-wide"><span>Endpoint URL</span><input value={serverForm.endpoint} onChange={(e) => setServerForm({ ...serverForm, endpoint: e.target.value })} placeholder="https://host.example/mcp" required /></label> : <>
                  <label className="planner-field"><span>Command</span><input value={serverForm.command} onChange={(e) => setServerForm({ ...serverForm, command: e.target.value })} placeholder="npx" required /></label>
                  <label className="planner-field"><span>Arguments (JSON array)</span><input value={serverForm.argsJson} onChange={(e) => setServerForm({ ...serverForm, argsJson: e.target.value })} placeholder='["-y", "@example/server"]' /></label>
                </>}
                {serverForm.transport === "http" ? <label className="planner-field mcp-wide"><span>Headers (JSON object, optional)</span><textarea rows={3} value={serverForm.headersJson} onChange={(e) => setServerForm({ ...serverForm, headersJson: e.target.value })} placeholder='{"Authorization":"Bearer …"} — leave blank to keep saved credentials' /></label> : <label className="planner-field mcp-wide"><span>Environment variables (JSON object, optional)</span><textarea rows={3} value={serverForm.envJson} onChange={(e) => setServerForm({ ...serverForm, envJson: e.target.value })} placeholder='{"GITHUB_TOKEN":"…"} — leave blank to keep saved values' /></label>}
              </div>
              <label className="mcp-enabled-toggle"><input type="checkbox" checked={serverForm.enabled} onChange={(e) => setServerForm({ ...serverForm, enabled: e.target.checked })} /> Enable this server for agent discovery</label>
              <div className="mcp-form-actions"><button type="submit" className="primary-button" disabled={busy}>{busy ? "Saving…" : "Save server"}</button></div>
            </form>
            <div className="section-heading mcp-list-heading"><h2>Connected servers</h2><span>{servers.length} configured</span></div>
            <div className="mcp-server-list">
              {servers.map((server) => (
                <article className="mcp-server-card" key={server.id}>
                  <div className="mcp-server-card-head"><div><strong>{server.name}</strong><span className="role-chip muted">{server.transport === "http" ? "HTTP" : "STDIO"}</span><span className={`status ${server.enabled ? "active" : "suspended"}`}>{server.enabled ? "Enabled" : "Disabled"}</span></div><small>{server.tool_count} cached tool(s){server.has_auth ? " · credentials configured" : ""}</small></div>
                  <p>{server.transport === "http" ? server.endpoint : `${server.command || ""} ${(server.args_json || "").replace(/^\[|\]$/g, "")}`}</p>
                  {server.last_error && <p className="mcp-server-error">Last connection error: {server.last_error}</p>}
                  {mcpTestResults[server.id] && <details className="mcp-discovered-tools"><summary>Latest discovery ({mcpTestResults[server.id].tool_count} tools)</summary><ul>{mcpTestResults[server.id].tools.map((tool) => <li key={tool.name}><strong>{tool.name}</strong> — {tool.description}</li>)}</ul></details>}
                  <div className="mcp-server-actions"><button type="button" onClick={() => testServer(server)} disabled={busy || !server.enabled}>Test & refresh tools</button><button type="button" onClick={() => editServer(server)} disabled={busy}>Edit</button><button type="button" className="danger-action" onClick={() => deleteServer(server)} disabled={busy}>Remove</button></div>
                </article>
              ))}
              {servers.length === 0 && <p className="planner-empty">No external MCP servers are configured yet.</p>}
            </div>
          </section>
        )}

        {tab === "logs" && (
          <section className="admin-section admin-logs-section">
            <div className="log-stats">
              <div className="log-stat"><strong>{logStats.total}</strong><small>Tool calls</small></div>
              <div className="log-stat ok"><strong>{logStats.completed}</strong><small>Completed</small></div>
              <div className="log-stat bad"><strong>{logStats.failed}</strong><small>Failed</small></div>
              <div className="log-stat"><strong>{logs.research_queries.length}</strong><small>Research queries</small></div>
            </div>
            <AdminToolbar
              query={logQuery} onQuery={setLogQuery} placeholder="Search by user, tool, or text…"
              chips={[["all", "All"], ["done", "Completed"], ["failed", "Failed"]]}
              filter={logFilter} onFilter={setLogFilter}
              extra={
                <div className="admin-chips" role="group" aria-label="Sort order">
                  <button type="button" className={`chip ${logOrder === "desc" ? "active" : ""}`} aria-pressed={logOrder === "desc"} onClick={() => setLogOrder("desc")}>Newest first</button>
                  <button type="button" className={`chip ${logOrder === "asc" ? "active" : ""}`} aria-pressed={logOrder === "asc"} onClick={() => setLogOrder("asc")}>Oldest first</button>
                </div>
              }
            />
            <div className="admin-log-list">
              {shownToolCalls.map((l, i) => (
                <details className={`log-row log-tile ${String(l.status || "").toLowerCase() === "failed" ? "failed" : ""}`} key={l.id || i} style={{"--i": i}}>
                  <summary>
                    <div className="log-summary-main">
                      <strong>{l.tool_id?.tool_info?.split("\n")[0] || "Tool invocation"}</strong>
                      <span className="log-user">{l.user_id?.username || "Unknown user"}</span>
                    </div>
                    <small>{l.called_at ? new Date(l.called_at).toLocaleString() : ""} · {l.status}</small>
                  </summary>
                  <div className="log-detail-content">
                    <h4>Arguments</h4>
                    <MarkedText text={formatLogPayload(l.input_args)} />
                    {l.output_result && <><h4>Result</h4><MarkedText text={String(l.output_result)} /></>}
                  </div>
                </details>
              ))}
              {shownToolCalls.length === 0 && <p className="planner-empty">No tool activity matches this search.</p>}
            </div>
            <div className="section-heading research-log-heading">
              <h2>Research activity</h2>
              <span>{shownResearch.length} of {logs.research_queries.length} shown</span>
            </div>
            <div className="admin-log-list">
              {shownResearch.map((r, i) => (
                <details className="log-row log-tile" key={r.id || i} style={{"--i": i}}>
                  <summary>
                    <div className="log-summary-main">
                      <strong>{r.query_text || "Research query"}</strong>
                      <span className="log-user">{r.user_id?.username || r.chat_id?.user_id?.username || "Unknown user"}</span>
                    </div>
                    <small>{r.timestamp ? new Date(r.timestamp).toLocaleString() : ""}</small>
                  </summary>
                  <div className="log-detail-content">
                    {r.summary && <MarkedText text={String(r.summary)} />}
                    {r.scraped_content && (
                      <details className="log-raw-detail">
                        <summary>Show retrieved content</summary>
                        <MarkedText text={String(r.scraped_content)} />
                      </details>
                    )}
                  </div>
                </details>
              ))}
              {shownResearch.length === 0 && <p className="planner-empty">No research activity matches this search.</p>}
            </div>
          </section>
        )}
      </main>
    </div>
  );
}
