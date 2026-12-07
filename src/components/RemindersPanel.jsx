import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

const empty = { title: "", description: "", trigger_time: "", recurrence_rule: "" };
const toLocalInput = (value) => { const d = new Date(value); return new Date(d.getTime() - d.getTimezoneOffset() * 60000).toISOString().slice(0, 16); };

export default function RemindersPanel({ sessionToken, onClose, addToast }) {
  const [items, setItems] = useState([]);
  const [form, setForm] = useState(empty);
  const [editing, setEditing] = useState(null);
  const [query, setQuery] = useState("");
  const [busy, setBusy] = useState(false);
  const [rag, setRag] = useState([]);
  const [searched, setSearched] = useState(false);

  const load = useCallback(async () => {
    try { setItems(await invoke("user_list_reminders", { sessionToken })); setSearched(false); }
    catch (e) { addToast(String(e), "error"); }
  }, [sessionToken, addToast]);
  useEffect(() => { load(); }, [load]);

  const save = async (e) => {
    e.preventDefault();
    if (!form.trigger_time || Number.isNaN(new Date(form.trigger_time).getTime())) { addToast("Choose a valid reminder date and time.", "error"); return; }
    setBusy(true);
    try {
      const input = { title: form.title.trim(), description: form.description.trim() || null, triggerTime: new Date(form.trigger_time).toISOString(), recurrenceRule: form.recurrence_rule || null };
      if (editing) await invoke("user_update_reminder", { id: editing, input, sessionToken });
      else await invoke("user_create_reminder", { input, sessionToken });
      setForm(empty); setEditing(null); await load(); addToast(editing ? "Reminder updated" : "Reminder saved", "success");
    } catch (e) { addToast(String(e), "error"); }
    finally { setBusy(false); }
  };
  const edit = (r) => { setEditing(r.id); setForm({ title: r.title, description: r.description || "", trigger_time: toLocalInput(r.trigger_time), recurrence_rule: r.recurrence_rule || "" }); };
  const remove = async (id) => { try { await invoke("user_delete_reminder", { id, sessionToken }); await load(); addToast("Reminder deleted", "success"); } catch (e) { addToast(String(e), "error"); } };
  const search = async (e) => { e.preventDefault(); if (!query.trim()) return; try { const result = await invoke("user_search_reminders", { query, sessionToken }); setRag(result.rag_matches || []); setItems(result.reminders || []); setSearched(true); } catch (e) { addToast(String(e), "error"); } };
  const reset = async () => { setQuery(""); setRag([]); await load(); };

  return <div className="reminder-backdrop" onMouseDown={(e) => { if (e.target === e.currentTarget) onClose(); }}>
    <aside className="reminder-drawer" role="dialog" aria-modal="true" aria-labelledby="reminders-title">
      <header><div><div className="auth-eyebrow">PERSONAL ORGANIZER</div><h2 id="reminders-title">Reminders</h2><p>Atlas can create, update, and remind you about tasks.</p></div><button onClick={onClose} aria-label="Close reminders">×</button></header>
      <form className="reminder-form" onSubmit={save}>
        <h3>{editing ? "Edit reminder" : "New reminder"}</h3>
        <input placeholder="Reminder title" aria-label="Reminder title" value={form.title} onChange={(e) => setForm({ ...form, title: e.target.value })} required maxLength={100} />
        <textarea placeholder="Description (optional)" aria-label="Reminder description" value={form.description} onChange={(e) => setForm({ ...form, description: e.target.value })} />
        <label htmlFor="reminder-trigger">Trigger time</label><input id="reminder-trigger" type="datetime-local" value={form.trigger_time} onChange={(e) => setForm({ ...form, trigger_time: e.target.value })} required />
        <label htmlFor="reminder-recurrence">Repeat</label><select id="reminder-recurrence" value={form.recurrence_rule} onChange={(e) => setForm({ ...form, recurrence_rule: e.target.value })}><option value="">Does not repeat</option><option value="daily">Daily</option><option value="weekly">Weekly</option><option value="monthly">Monthly</option><option value="yearly">Yearly</option><option value="every 2 hours">Every 2 hours</option><option value="every 30 minutes">Every 30 minutes</option><option value="every 2 days">Every 2 days</option></select>
        <div className="reminder-form-actions"><button disabled={busy}>{busy ? "Saving…" : editing ? "Save changes" : "Add reminder"}</button>{editing && <button type="button" onClick={() => { setEditing(null); setForm(empty); }}>Cancel</button>}</div>
      </form>
      <form className="reminder-search" onSubmit={search}><input placeholder="Search your reminders with memory RAG…" aria-label="Search reminders" value={query} onChange={(e) => setQuery(e.target.value)} /><button>Search</button>{searched && <button type="button" className="clear-search" onClick={reset}>Clear</button>}</form>
      {rag.length > 0 && <div className="rag-results"><strong>Related memory context</strong>{rag.map((r, i) => <p key={i}>{r}</p>)}</div>}
      <div className="reminder-list-heading"><strong>{searched ? "Search results" : "Your reminders"}</strong><span>{items.length} {items.length === 1 ? "item" : "items"}</span></div>
      <div className="reminder-list">{items.map((r) => <article className="reminder-item" key={r.id}><div className="reminder-item-main"><strong>{r.title}</strong>{r.description && <p>{r.description}</p>}<small>{new Date(r.trigger_time).toLocaleString()} · {r.recurrence_rule || "No recurrence"}</small><span className={`reminder-status ${r.status === "pending" ? "pending" : "done"}`}>{r.status === "pending" ? "Scheduled" : r.status}</span></div><div className="reminder-item-actions"><button onClick={() => edit(r)}>Edit</button><button onClick={() => remove(r.id)}>Delete</button></div></article>)}{items.length === 0 && <p className="empty-reminders">{searched ? "No matching reminders were found." : "No reminders yet. Create one above or ask Atlas to add it for you."}</p>}</div>
    </aside>
  </div>;
}
