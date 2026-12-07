import { useRef } from "react";
import MessageBubble from "./MessageBubble.jsx";
import { LogoIcon } from "./icons.jsx";

export default function MessageList({ messages, toolCalls = [], isStreaming, loadingChat, endRef }) {
  const innerRef = useRef(null);
  const toolCallsByTurn = new Map();
  for (const call of toolCalls) {
    if (!call.turn_id) continue;
    const existing = toolCallsByTurn.get(call.turn_id) || [];
    existing.push(call);
    toolCallsByTurn.set(call.turn_id, existing);
  }

  return (
    <div className="messages">
      <div className="messages-inner" ref={innerRef}>
        {loadingChat ? (
          <div className="chat-loading">
            <div className="loading-spinner" />
            <span>Loading conversation...</span>
          </div>
        ) : messages.length === 0 ? (
          <div className="empty-state">
            <div className="empty-state-icon">
              <LogoIcon size={26} sw={1.5} />
            </div>
            <h2>What can I help with?</h2>
            <p>Start a conversation with Atlas.</p>
          </div>
        ) : (
          messages.map((msg, i) => (
            <MessageBubble
              key={msg.id}
              msg={msg}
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
