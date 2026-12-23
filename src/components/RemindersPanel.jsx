import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useDelayedUnmount } from "../hooks/useDelayedUnmount.js";
import { XIcon, ClockIcon } from "./icons.jsx";

const empty = { title: "", description: "", trigger_time: "", recurrence_rule: "" };
const toLocalInput = (value) => { const d = new Date(value); return new Date(d.getTime() - d.getTimezoneOffset() * 60000).toISOString().slice(0, 16); };

/*
 * Reminders — "The Planner": a wide two-pane drawer. Create/edit lives on the
 * left, the live list (search, stats, sort, hide-done) on the right, so the
 * whole organizer is visible at once instead of stacked in one column.
 */
export default function RemindersPanel({ sessionToken, onClose, addToast, open = true }) {
  // Stays mounted through the drawer's CSS exit transition, then unmounts.
  const mounted = useDelayedUnmount(open, 360);
  const [items, setItems] = useState([]);
  const [form, setForm] = useState(empty);
  const [editing, setEditing] = useState(null);
  const [query, setQuery] = useState("");
  const [busy, setBusy] = useState(false);
  const [searched, setSearched] = useState(false);
  // Client-side list controls: keep long reminder lists manageable.
  const [sortBy, setSortBy] = useState("soonest"); // soonest | title | status
  const [hideDone, setHideDone] = useState(false);

  const load = useCallback(async () => {
    if (!open) return; // don't fetch while the drawer is closed/animating out
    try { setItems(await invoke("user_list_reminders", { sessionToken })); setSearched(false); }
    catch (e) { addToast(String(e), "error"); }
  }, [sessionToken, addToast, open]);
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
  const search = async (e) => { e.preventDefault(); if (!query.trim()) return; try { const result = await invoke("user_search_reminders", { query, sessionToken }); setItems(result.reminders || []); setSearched(true); } catch (e) { addToast(String(e), "error"); } };
  const reset = async () => { setQuery(""); await load(); };

  // Derived view of the loaded reminders — sorting/filtering happens in the UI,
  // the backend list stays the source of truth.
  const shownItems = useMemo(() => {
    let list = [...items];
    if (hideDone) list = list.filter((r) => r.status === "pending");
    list.sort((a, b) => {
      if (sortBy === "title") return String(a.title || "").localeCompare(String(b.title || ""));
      if (sortBy === "status") {
        const s = (a.status === "pending" ? 0 : 1) - (b.status === "pending" ? 0 : 1);
        return s || new Date(a.trigger_time) - new Date(b.trigger_time);
      }
      return new Date(a.trigger_time) - new Date(b.trigger_time);
    });
    return list;
  }, [items, sortBy, hideDone]);

  // Real stats computed from the loaded list.
  const stats = useMemo(() => {
    const now = Date.now();
    const pending = items.filter((r) => r.status === "pending");
    const done = items.length - pending.length;
    const overdue = pending.filter((r) => new Date(r.trigger_time).getTime() < now).length;
    return { scheduled: pending.length, done, overdue };
  }, [items]);

  if (!mounted) return null;
  return (
    <div className={`planner-backdrop ${open ? "open" : ""}`} onMouseDown={(e) => { if (e.target === e.currentTarget) onClose(); }}>
      <aside className="planner" role="dialog" aria-modal="true" aria-labelledby="reminders-title">
        <header className="planner-head">
          <div>
            <div className="auth-eyebrow">Personal organizer</div>
            <h2 id="reminders-title">Reminders</h2>
            <p>Atlas can create, update, and remind you about tasks.</p>
          </div>
          <button onClick={onClose} aria-label="Close reminders"><XIcon size={15} /></button>
        </header>

        <div className="planner-stats">
          <div className="planner-stat"><strong>{stats.scheduled}</strong><small>Scheduled</small></div>
          <div className="planner-stat accent"><strong>{stats.overdue}</strong><small>Overdue</small></div>
          <div className="planner-stat"><strong>{stats.done}</strong><small>Completed</small></div>
        </div>

        <div className="planner-body">
          <form className="planner-form" onSubmit={save}>
            <h3>{editing ? "Edit reminder" : "New reminder"}</h3>
            <label className="planner-field">
              <span>Title</span>
              <input placeholder="e.g. Team sync" aria-label="Reminder title" value={form.title} onChange={(e) => setForm({ ...form, title: e.target.value })} required maxLength={100} />
            </label>
            <label className="planner-field">
              <span>Description <em>optional</em></span>
              <textarea placeholder="What is this about?" aria-label="Reminder description" value={form.description} onChange={(e) => setForm({ ...form, description: e.target.value })} />
            </label>
            <label className="planner-field">
              <span>Trigger time</span>
              <input id="reminder-trigger" type="datetime-local" value={form.trigger_time} onChange={(e) => setForm({ ...form, trigger_time: e.target.value })} required />
            </label>
            <label className="planner-field">
              <span>Repeat</span>
              <select id="reminder-recurrence" value={form.recurrence_rule} onChange={(e) => setForm({ ...form, recurrence_rule: e.target.value })}>
                <option value="">Does not repeat</option>
                <option value="daily">Daily</option>
                <option value="weekly">Weekly</option>
                <option value="monthly">Monthly</option>
                <option value="yearly">Yearly</option>
                <option value="every 2 hours">Every 2 hours</option>
                <option value="every 30 minutes">Every 30 minutes</option>
                <option value="every 2 days">Every 2 days</option>
              </select>
            </label>
            <div className="planner-form-actions">
              <button disabled={busy}>{busy ? "Saving…" : editing ? "Save changes" : "Add reminder"}</button>
              {editing && <button type="button" className="quiet" onClick={() => { setEditing(null); setForm(empty); }}>Cancel</button>}
            </div>
          </form>

          <div className="planner-list">
            <form className="planner-search" onSubmit={search}>
              <input placeholder="Search your reminders by title or description…" aria-label="Search reminders" value={query} onChange={(e) => setQuery(e.target.value)} />
              <button>Search</button>
              {searched && <button type="button" className="clear-search" onClick={reset}>Clear</button>}
            </form>
            <div className="planner-list-head">
              <strong>{searched ? "Search results" : "Your reminders"}</strong>
              <span>{shownItems.length} {shownItems.length === 1 ? "item" : "items"}</span>
            </div>
            {items.length > 1 && (
              <div className="reminder-controls">
                <button
                  type="button"
                  className={`chip ${hideDone ? "active" : ""}`}
                  aria-pressed={hideDone}
                  onClick={() => setHideDone(!hideDone)}
                >
                  {hideDone ? "Showing open only" : "Hide done"}
                </button>
                <label className="sort-select-wrap">
                  <span>Sort</span>
                  <select value={sortBy} onChange={(e) => setSortBy(e.target.value)} aria-label="Sort reminders">
                    <option value="soonest">Soonest first</option>
                    <option value="title">Title A–Z</option>
                    <option value="status">Status</option>
                  </select>
                </label>
              </div>
            )}
            <div className="planner-items">
              {shownItems.map((r) => (
                <article className={`reminder-card ${r.status !== "pending" ? "is-done" : ""}`} key={r.id}>
                  <div className="reminder-card-main">
                    <strong>{r.title}</strong>
                    {r.description && <p>{r.description}</p>}
                    <div className="reminder-card-meta">
                      <span className="meta-when"><ClockIcon size={11} /> {new Date(r.trigger_time).toLocaleString()}</span>
                      <span className="meta-repeat">{r.recurrence_rule || "No recurrence"}</span>
                      <span className={`reminder-status ${r.status === "pending" ? "pending" : "done"}`}>{r.status === "pending" ? "Scheduled" : r.status}</span>
                    </div>
                  </div>
                  <div className="reminder-card-actions">
                    <button onClick={() => edit(r)}>Edit</button>
                    <button className="danger" onClick={() => remove(r.id)}>Delete</button>
                  </div>
                </article>
              ))}
              {shownItems.length === 0 && (
                <div className="planner-empty">
                  {searched
                    ? "No matching reminders were found."
                    : items.length > 0
                      ? "Nothing here — every reminder is marked done."
                      : "No reminders yet. Create one here, or just ask Atlas in a chat."}
                </div>
              )}
            </div>
          </div>
        </div>
      </aside>
    </div>
  );
}
