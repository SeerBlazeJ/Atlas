import { useRef } from "react";
import MessageBubble from "./MessageBubble.jsx";
import { FileIcon, SparklesIcon, CompassIcon, ClockIcon, MessageIcon } from "./icons.jsx";

const SUGGESTIONS = [
  { icon: FileIcon, title: "Summarize a document", desc: "Drop a PDF or report and get the key points.", text: "Summarize a document for me" },
  { icon: SparklesIcon, title: "Brainstorm ideas", desc: "Think through concepts, names, or plans together.", text: "Help me brainstorm ideas for a project" },
  { icon: CompassIcon, title: "Explain a piece of code", desc: "Paste code and get a plain-language walkthrough.", text: "Explain what a piece of code does" },
  { icon: ClockIcon, title: "Plan my day", desc: "Turn a pile of to-dos into a realistic schedule.", text: "Help me plan my day" },
];

/* Time-aware greeting — a small human touch, computed at render. */
function greeting() {
  const h = new Date().getHours();
  if (h < 5) return "Burning the midnight oil";
  if (h < 12) return "Good morning";
  if (h < 18) return "Good afternoon";
  return "Good evening";
}

/* Welcome hero: the stage's landing composition — greeting, suggestion cards,
   and a quick way back into recent conversations. Every action is real. */
function WelcomeHero({ username, chatList, onOpenChat, onSuggestion }) {
  return (
    <div className="hero">
      <div className="hero-eyebrow">
        {new Date().toLocaleDateString(undefined, { weekday: "long", month: "long", day: "numeric" })}
      </div>
      <h1 className="hero-title">
        {greeting()}{username ? `, ${username}` : ""}.
      </h1>
      <p className="hero-sub">What are we building, solving, or exploring today?</p>

      <div className="hero-grid">
        {SUGGESTIONS.map(({ icon: Icon, title, desc, text }) => (
          <button key={title} type="button" className="hero-card" onClick={() => onSuggestion(text)}>
            <span className="hero-card-icon"><Icon size={17} /></span>
            <span className="hero-card-copy">
              <strong>{title}</strong>
              <small>{desc}</small>
            </span>
          </button>
        ))}
      </div>

      {chatList.length > 0 && (
        <div className="hero-recent">
          <span className="hero-recent-label">Jump back in</span>
          <div className="hero-recent-chips">
            {chatList.slice(0, 4).map((c) => (
              <button key={c.id} type="button" className="recent-chip" onClick={() => onOpenChat(c.id)} title={`Open "${c.title}"`}>
                <MessageIcon size={12} />
                <span>{c.title}</span>
              </button>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}

/* Skeleton mirrors the turn layout so opening a chat doesn't jump. */
function ThreadSkeleton() {
  return (
    <div className="chat-skeleton" aria-busy="true" aria-label="Loading conversation">
      <div className="chat-skeleton-row user">
        <div className="chat-skeleton-lines">
          <div className="chat-skeleton-line" style={{ width: "46%" }} />
          <div className="chat-skeleton-line" style={{ width: "30%" }} />
        </div>
      </div>
      <div className="chat-skeleton-row">
        <div className="chat-skeleton-avatar" />
        <div className="chat-skeleton-lines">
          <div className="chat-skeleton-line" />
          <div className="chat-skeleton-line" style={{ width: "78%" }} />
          <div className="chat-skeleton-line short" />
        </div>
      </div>
      <div className="chat-skeleton-row user">
        <div className="chat-skeleton-lines">
          <div className="chat-skeleton-line" style={{ width: "52%" }} />
        </div>
      </div>
      <div className="chat-skeleton-row">
        <div className="chat-skeleton-avatar" />
        <div className="chat-skeleton-lines">
          <div className="chat-skeleton-line" />
          <div className="chat-skeleton-line short" />
        </div>
      </div>
    </div>
  );
}

export default function MessageList({
  messages,
  toolCalls = [],
  isStreaming,
  loadingChat,
  endRef,
  onSuggestion,
  username,
  chatList = [],
  onOpenChat,
}) {
  const innerRef = useRef(null);
  const toolCallsByTurn = new Map();
  for (const call of toolCalls) {
    if (!call.turn_id) continue;
    const existing = toolCallsByTurn.get(call.turn_id) || [];
    existing.push(call);
    toolCallsByTurn.set(call.turn_id, existing);
  }

  return (
    <div className="stage-scroll">
      <div className="thread" ref={innerRef}>
        {loadingChat ? (
          <ThreadSkeleton />
        ) : messages.length === 0 ? (
          <WelcomeHero username={username} chatList={chatList} onOpenChat={onOpenChat} onSuggestion={onSuggestion} />
        ) : (
          messages.map((msg, i) => (
            <MessageBubble
              key={msg.id}
              msg={msg}
              index={i}
              persistedToolCalls={toolCallsByTurn.get(msg.turnId || msg.turn_id) || []}
              streaming={isStreaming && i === messages.length - 1 && msg.role === "bot"}
            />
          ))
        )}
        <div ref={endRef} />
      </div>
    </div>
  );
}
