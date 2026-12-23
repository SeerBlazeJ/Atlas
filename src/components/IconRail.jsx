import { LogoIcon, PlusIcon, SearchIcon, BellIcon, SettingsIcon } from "./icons.jsx";

/*
 * IconRail — the always-present primary navigation spine (desktop).
 * Icon + tooltip buttons; one click reaches every surface of Atlas from
 * anywhere. Presentation only: every action is a callback from App.
 */
export default function IconRail({ username, onNewChat, onOpenSearch, onOpenReminders, onOpenSettings }) {
  const initial = (username || "A").slice(0, 1).toUpperCase();
  return (
    <nav className="rail" aria-label="Primary navigation">
      <button
        type="button"
        className="rail-brand"
        onClick={onOpenSearch}
        title="Atlas — quick search (Ctrl+K)"
        aria-label="Atlas quick search"
      >
        <LogoIcon size={21} />
        <span className="rail-tip">Atlas — quick search <kbd>Ctrl K</kbd></span>
      </button>

      <div className="rail-group">
        <button type="button" className="rail-btn" onClick={onNewChat} aria-label="Start a new chat">
          <PlusIcon size={18} />
          <span className="rail-tip">New chat</span>
        </button>
        <button type="button" className="rail-btn" onClick={onOpenSearch} aria-label="Search chats and actions">
          <SearchIcon size={18} />
          <span className="rail-tip">Search <kbd>Ctrl K</kbd></span>
        </button>
        <button type="button" className="rail-btn" onClick={onOpenReminders} aria-label="Open reminders and memory">
          <BellIcon size={18} />
          <span className="rail-tip">Reminders &amp; memory</span>
        </button>
        <button type="button" className="rail-btn" onClick={onOpenSettings} aria-label="Open settings">
          <SettingsIcon size={18} />
          <span className="rail-tip">Settings</span>
        </button>
      </div>

      <div className="rail-foot">
        <button
          type="button"
          className="rail-avatar"
          onClick={onOpenSettings}
          aria-label="Account and settings"
        >
          {initial}
          <span className="rail-tip">{username || "Account"}</span>
        </button>
      </div>
    </nav>
  );
}
