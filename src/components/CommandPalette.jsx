import { useEffect, useMemo, useRef, useState } from "react";
import { useDelayedUnmount } from "../hooks/useDelayedUnmount.js";
import HighlightText from "./HighlightText.jsx";
import {
  SearchIcon,
  PlusIcon,
  SettingsIcon,
  ClockIcon,
  SunIcon,
  MoonIcon,
  MessageIcon,
} from "./icons.jsx";

/*
 * Command palette (Ctrl/Cmd+K) — quick search across chats plus run-anywhere
 * actions. Keyboard-first: arrows move, Enter runs, Escape closes. Pure CSS
 * motion (opacity + transform) with a delayed unmount for the exit transition.
 */
const CHAT_RESULT_LIMIT = 8;

export default function CommandPalette({
  open,
  onClose,
  chats = [],
  activeChatId,
  onOpenChat,
  onNewChat,
  onOpenSettings,
  onOpenReminders,
  onToggleTheme,
  theme,
}) {
  const mounted = useDelayedUnmount(open, 220);
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);
  const inputRef = useRef(null);
  const listRef = useRef(null);

  useEffect(() => {
    if (open) {
      setQuery("");
      setActiveIndex(0);
    }
  }, [open]);

  useEffect(() => {
    if (mounted) inputRef.current?.focus();
  }, [mounted]);

  const actions = useMemo(
    () => [
      { id: "new-chat", icon: PlusIcon, label: "Start a new chat", run: onNewChat },
      { id: "settings", icon: SettingsIcon, label: "Open settings", run: onOpenSettings },
      { id: "reminders", icon: ClockIcon, label: "Open reminders & memory", run: onOpenReminders },
      {
        id: "theme",
        icon: theme === "light" ? MoonIcon : SunIcon,
        label: theme === "light" ? "Switch to the dark theme" : "Switch to the light theme",
        run: onToggleTheme,
      },
    ],
    [theme, onNewChat, onOpenSettings, onOpenReminders, onToggleTheme]
  );

  const q = query.trim().toLowerCase();
  const filteredActions = useMemo(
    () => actions.filter((a) => !q || a.label.toLowerCase().includes(q)),
    [actions, q]
  );
  const filteredChats = useMemo(
    () =>
      chats
        .filter((c) => !q || String(c.title || "").toLowerCase().includes(q))
        .slice(0, CHAT_RESULT_LIMIT),
    [chats, q]
  );

  const items = useMemo(
    () => [
      ...filteredActions.map((a) => ({ type: "action", ...a })),
      ...filteredChats.map((c) => ({ type: "chat", chat: c })),
    ],
    [filteredActions, filteredChats]
  );
  const total = items.length;

  useEffect(() => {
    setActiveIndex((i) => (total === 0 ? 0 : Math.min(i, total - 1)));
  }, [total]);

  useEffect(() => {
    const el = listRef.current?.querySelector('[data-active="true"]');
    el?.scrollIntoView({ block: "nearest" });
  }, [activeIndex]);

  const run = (item) => {
    onClose();
    if (item.type === "action") item.run();
    else onOpenChat(item.chat.id);
  };

  const onKeyDown = (e) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setActiveIndex((i) => (total ? (i + 1) % total : 0));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActiveIndex((i) => (total ? (i - 1 + total) % total : 0));
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (items[activeIndex]) run(items[activeIndex]);
    } else if (e.key === "Escape") {
      onClose();
    }
  };

  if (!mounted) return null;

  const renderItem = (item, index) => {
    const Icon = item.type === "action" ? item.icon : MessageIcon;
    const label = item.type === "action" ? item.label : item.chat.title;
    const isCurrent = item.type === "chat" && item.chat.id === activeChatId;
    return (
      <div
        key={item.type === "action" ? item.id : `chat-${item.chat.id}`}
        className={`command-item ${isCurrent ? "current-chat" : ""}`}
        data-active={index === activeIndex ? "true" : "false"}
        role="option"
        aria-selected={index === activeIndex}
        tabIndex={-1}
        onMouseMove={() => setActiveIndex(index)}
        onClick={() => run(item)}
      >
        <span className="command-item-icon">
          <Icon size={15} />
        </span>
        <span className="command-item-label">
          <HighlightText text={label} query={query} />
        </span>
        {item.type === "chat" && (
          <span className="command-item-meta">{isCurrent ? "Current chat" : "Open chat"}</span>
        )}
      </div>
    );
  };

  let cursor = 0;

  return (
    <div
      className={`command-backdrop ${open ? "open" : ""}`}
      onMouseDown={(e) => e.target === e.currentTarget && onClose()}
    >
      <div className="command-palette" role="dialog" aria-modal="true" aria-label="Quick search">
        <div className="command-input-row">
          <SearchIcon size={15} />
          <input
            ref={inputRef}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setActiveIndex(0);
            }}
            onKeyDown={onKeyDown}
            placeholder="Search chats and actions…"
            aria-label="Search chats and actions"
            role="combobox"
            aria-expanded="true"
            aria-controls="command-list"
            aria-activedescendant={total ? `command-opt-${activeIndex}` : undefined}
            spellCheck="false"
          />
          <span className="command-esc" aria-hidden="true">esc</span>
        </div>
        <div className="command-list" id="command-list" role="listbox" ref={listRef}>
          {filteredActions.length > 0 && <div className="command-group-label">Actions</div>}
          {filteredActions.map((a) => renderItem({ type: "action", ...a }, cursor++))}
          {filteredChats.length > 0 && <div className="command-group-label">Chats</div>}
          {filteredChats.map((c) => renderItem({ type: "chat", chat: c }, cursor++))}
          {total === 0 && (
            <div className="command-empty">
              {query ? <>No matches for “{query}”</> : "Nothing to search yet."}
            </div>
          )}
        </div>
        <div className="command-footer">
          <span><kbd>↑</kbd><kbd>↓</kbd> navigate</span>
          <span><kbd>↵</kbd> open</span>
          <span><kbd>esc</kbd> close</span>
          <span className="command-footer-brand">Atlas</span>
        </div>
      </div>
    </div>
  );
}
