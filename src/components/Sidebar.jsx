import { useRef, useState } from "react";
import {
  LogoIcon,
  PlusIcon,
  SearchIcon,
  MessageIcon,
  PencilIcon,
  TrashIcon,
  CheckIcon,
  XIcon,
  SettingsIcon,
} from "./icons.jsx";

/*
 * One row in the chat history. Hover/focus reveals Rename and Delete actions; Delete uses a
 * two-step inline confirm (trash -> check/x) instead of a modal, and Rename swaps the title
 * for an inline input (Enter commits, Escape cancels).
 */
function HistoryRow({ chat, active, actionsDisabled, index, onOpen, onRename, onDelete }) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(chat.title);
  const [confirming, setConfirming] = useState(false);
  const committedRef = useRef(false);

  const startEditing = () => {
    setDraft(chat.title);
    committedRef.current = false;
    setConfirming(false);
    setEditing(true);
  };

  const commit = () => {
    if (committedRef.current) return;
    committedRef.current = true;
    const clean = draft.trim();
    if (clean && clean !== chat.title) onRename(chat.id, clean);
    setEditing(false);
  };

  if (editing) {
    return (
      <div className="history-item editing" onClick={(e) => e.stopPropagation()}>
        <MessageIcon size={14} className="history-item-icon" />
        <input
          className="rename-input"
          value={draft}
          autoFocus
          maxLength={80}
          aria-label="Chat name"
          onChange={(e) => setDraft(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => {
            if (e.key === "Enter") commit();
            else if (e.key === "Escape") {
              committedRef.current = true;
              setEditing(false);
            }
          }}
        />
      </div>
    );
  }

  return (
    <div
      className={`history-item stagger-item ${active ? "active" : ""}`}
      style={{ "--i": index }}
      role="button"
      tabIndex={0}
      onClick={() => onOpen(chat.id)}
      onKeyDown={(e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          onOpen(chat.id);
        }
      }}
    >
      <MessageIcon size={14} className="history-item-icon" />
      <span className="history-item-title">{chat.title}</span>
      <span
        className="history-item-actions"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => e.stopPropagation()}
        onMouseLeave={() => setConfirming(false)}
      >
        {confirming ? (
          <>
            <button
              type="button"
              className="history-action danger"
              title="Confirm delete"
              aria-label="Confirm delete chat"
              onClick={() => onDelete(chat.id)}
            >
              <CheckIcon size={13} />
            </button>
            <button
              type="button"
              className="history-action"
              title="Cancel"
              aria-label="Cancel delete"
              onClick={() => setConfirming(false)}
            >
              <XIcon size={13} />
            </button>
          </>
        ) : (
          <>
            <button
              type="button"
              className="history-action"
              title="Rename chat"
              aria-label="Rename chat"
              disabled={actionsDisabled}
              onClick={startEditing}
            >
              <PencilIcon size={12} />
            </button>
            <button
              type="button"
              className="history-action danger"
              title="Delete chat"
              aria-label="Delete chat"
              disabled={actionsDisabled}
              onClick={() => setConfirming(true)}
            >
              <TrashIcon size={12} />
            </button>
          </>
        )}
      </span>
    </div>
  );
}

export default function Sidebar({
  chatList,
  activeChatId,
  onOpenChat,
  onNewChat,
  onRenameChat,
  onDeleteChat,
  isStreaming,
  open,
  onClose,
  username,
  onOpenSettings,
  onOpenReminders,
}) {
  const [search, setSearch] = useState("");

  const filtered = chatList.filter((c) =>
    c.title.toLowerCase().includes(search.toLowerCase())
  );

  const grouped = {
    Today: [],
    Yesterday: [],
    Earlier: [],
  };

  const now = new Date();
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const yesterday = today - 86400000;

  filtered.forEach((c) => {
    const date = c.updated_at ? new Date(c.updated_at).getTime() : 0;
    if (date >= today) {
      grouped.Today.push(c);
    } else if (date >= yesterday) {
      grouped.Yesterday.push(c);
    } else {
      grouped.Earlier.push(c);
    }
  });

  // The chat currently generating can neither be renamed (the turn-end save would
  // overwrite the title) nor deleted (the backend still writes to it).
  const actionsDisabled = (id) => isStreaming && id === activeChatId;

  let itemIndex = 0;

  return (
    <>
      {/* Kept mounted so the fade-out transition can play; visibility handles a11y. */}
      <div
        className={`sidebar-overlay ${open ? "show" : ""}`}
        onClick={onClose}
        aria-hidden={!open}
      />
      <aside className={`sidebar ${open ? "open" : ""}`}>
        <div className="sidebar-header">
          <LogoIcon size={24} sw={2.5} />
          Atlas
        </div>
        <button
          className="new-chat-btn"
          onClick={() => { onNewChat(); onClose(); }}
        >
          <PlusIcon size={18} sw={2.5} />
          New Conversation
        </button>
        <div className="search-box">
          <SearchIcon size={14} />
          <input
            type="text"
            placeholder="Search conversations..."
            aria-label="Search chats"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
        </div>
        <div className="history">
          {Object.entries(grouped).map(([label, items]) => (
            items.length > 0 && (
              <div key={label}>
                <div className="history-group-label">{label}</div>
                {items.map((c) => (
                  <HistoryRow
                    key={c.id}
                    chat={c}
                    active={c.id === activeChatId}
                    actionsDisabled={actionsDisabled(c.id)}
                    index={itemIndex++}
                    onOpen={(id) => { onOpenChat(id); onClose(); }}
                    onRename={onRenameChat}
                    onDelete={onDeleteChat}
                  />
                ))}
              </div>
            )
          ))}
          {filtered.length === 0 && chatList.length > 0 && (
            <div className="history-empty">No results for "{search}"</div>
          )}
          {chatList.length === 0 && (
            <div className="history-empty">
              <MessageIcon size={32} sw={1.5} />
              <p>Your conversations will appear here</p>
            </div>
          )}
        </div>
        <div className="sidebar-footer">
          <button className="sidebar-reminders" onClick={onOpenReminders}>
            <span className="sidebar-reminder-dot" />
            Reminders & Memory
          </button>
          <div className="sidebar-account">
            <div className="sidebar-user-avatar">
              {(username || "A").slice(0, 1).toUpperCase()}
            </div>
            <div className="sidebar-user-meta">
              <strong>{username || "Atlas User"}</strong>
              <small>Local Account</small>
            </div>
            <button
              type="button"
              className="sidebar-settings-btn"
              onClick={onOpenSettings}
              title="Settings"
              aria-label="Settings"
            >
              <SettingsIcon size={18} />
            </button>
          </div>
        </div>
      </aside>
    </>
  );
}
