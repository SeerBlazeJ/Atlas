import { useRef, useState } from "react";
import HighlightText from "./HighlightText.jsx";
import {
  PlusIcon,
  SearchIcon,
  MessageIcon,
  PencilIcon,
  TrashIcon,
  CheckIcon,
  XIcon,
  BellIcon,
} from "./icons.jsx";

/*
 * One row in the chat history. Hover/focus reveals Rename and Delete actions; Delete uses a
 * two-step inline confirm (trash -> check/x) instead of a modal, and Rename swaps the title
 * for an inline input (Enter commits, Escape cancels).
 */
function HistoryRow({ chat, active, actionsDisabled, index, query = "", onOpen, onRename, onDelete }) {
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
      <span className="history-item-title"><HighlightText text={chat.title} query={query} /></span>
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

/*
 * ChatColumn — conversation history beside the stage. Collapsible on desktop
 * (the StageHeader panel toggle drives it); overlay drawer on narrow windows.
 */
export default function ChatColumn({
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

  // The chat currently generating can neither be renamed (the turn-end save would
  // overwrite the title) nor deleted (the backend still writes to it).
  const actionsDisabled = (id) => isStreaming && id === activeChatId;

  let itemIndex = 0;

  return (
    <>
      {/* Mobile overlay: hidden by CSS on desktop widths. */}
      <div className={`column-overlay ${open ? "show" : ""}`} onClick={onClose} aria-hidden={!open} />
      <aside className={`chat-column ${open ? "open" : ""}`} aria-label="Chat history">
        <div className="column-head">
          <div className="column-title">
            <span className="column-eyebrow">Workspace</span>
            <strong>Chats</strong>
          </div>
        </div>

        <button type="button" className="column-new" onClick={() => { onNewChat(); onClose(); }}>
          <PlusIcon size={14} />
          New chat
        </button>

        <div className="search-box">
          <SearchIcon size={13} />
          <input
            type="text"
            placeholder="Search chats"
            aria-label="Search chats"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
          {search && (
            <button
              type="button"
              className="search-clear"
              onClick={() => setSearch("")}
              aria-label="Clear search"
              title="Clear search"
            >
              <XIcon size={11} />
            </button>
          )}
        </div>
        {search && (
          <div className="search-results-count" aria-live="polite">
            {filtered.length === 0
              ? "No chats match your search"
              : `${filtered.length} ${filtered.length === 1 ? "chat" : "chats"} match`}
          </div>
        )}

        <div className="history">
          {filtered.map((c) => (
            <HistoryRow
              key={c.id}
              chat={c}
              active={c.id === activeChatId}
              actionsDisabled={actionsDisabled(c.id)}
              index={itemIndex++}
              query={search}
              onOpen={(id) => { onOpenChat(id); onClose(); }}
              onRename={onRenameChat}
              onDelete={onDeleteChat}
            />
          ))}
          {filtered.length === 0 && chatList.length > 0 && (
            <div className="history-empty">No chats found</div>
          )}
          {chatList.length === 0 && (
            <div className="history-empty">
              <MessageIcon size={30} sw={1.5} />
              No conversations yet
            </div>
          )}
        </div>

        <div className="column-foot">
          <button type="button" className="column-reminders" onClick={onOpenReminders}>
            <BellIcon size={14} />
            Reminders &amp; memory
          </button>
          {/* One settings entry per surface: this row opens Settings (the rail
              gear is its desktop twin); no extra gear buttons anywhere. */}
          <button
            type="button"
            className="column-account"
            onClick={onOpenSettings}
            title="Account and settings"
          >
            <div className="column-user-avatar">{(username || "A").slice(0, 1).toUpperCase()}</div>
            <div className="column-user-meta">
              <strong>{username || "Atlas user"}</strong>
              <small>Local account</small>
            </div>
          </button>
        </div>
      </aside>
    </>
  );
}
