import { memo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { BotMessage } from "./MarkdownRenderer.jsx";
import {
  LogoIcon,
  CopyIcon,
  CheckIcon,
  ExternalLinkIcon,
  FileIcon,
  ChevronDownIcon,
  WrenchIcon,
  CompassIcon,
  LayersIcon,
  BanIcon,
} from "./icons.jsx";

function formatBytes(bytes) {
  if (!bytes || bytes === 0) return "0 B";
  const k = 1024;
  const sizes = ["B", "KB", "MB", "GB"];
  const i = Math.floor(Math.log(bytes) / Math.log(k));
  return parseFloat((bytes / Math.pow(k, i)).toFixed(1)) + " " + sizes[i];
}

function FileCard({ file }) {
  const [copied, setCopied] = useState(false);
  const ext = (file.name || "").split(".").pop().toLowerCase();

  const handleOpen = () => {
    invoke("open_file_in_system", { path: file.path }).catch((err) => {
      console.error("Failed to open file:", err);
    });
  };

  const handleCopyPath = () => {
    navigator.clipboard?.writeText(file.path);
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  };

  const getFileBadgeClass = () => {
    switch (ext) {
      case "pdf":
        return "badge-pdf";
      case "docx":
      case "doc":
        return "badge-word";
      case "pptx":
      case "ppt":
        return "badge-ppt";
      case "rs":
      case "py":
      case "js":
      case "jsx":
      case "ts":
      case "tsx":
        return "badge-code";
      default:
        return "badge-file";
    }
  };

  return (
    <div className="generated-file-card">
      <div className="file-card-header">
        <div className="file-info">
          <div className={`file-icon ${getFileBadgeClass()}`}>
            <FileIcon size={18} />
          </div>
          <div className="file-details">
            <span className="file-name" title={file.name}>{file.name}</span>
            <span className="file-meta">{formatBytes(file.size)} • {file.path}</span>
          </div>
        </div>
        <span className={`file-ext-chip ${getFileBadgeClass()}`}>.{ext}</span>
      </div>

      <div className="file-card-actions">
        <button className="file-btn primary" onClick={handleOpen} title="Open file in system viewer">
          <ExternalLinkIcon size={13} />
          Open File
        </button>
        <button className="file-btn secondary" onClick={handleCopyPath} title="Copy absolute file path">
          {copied ? "Copied!" : "Copy Path"}
        </button>
      </div>
    </div>
  );
}

function ThinkingSection({ content, isLive }) {
  const [expanded, setExpanded] = useState(false);

  if (!content) return null;

  return (
    <div className="thinking-accordion">
      <div
        className="thinking-header"
        role="button"
        tabIndex={0}
        aria-expanded={expanded}
        onClick={() => setExpanded(!expanded)}
        onKeyDown={(e) => {
          if (e.key === "Enter" || e.key === " ") {
            e.preventDefault();
            setExpanded(!expanded);
          }
        }}
      >
        <div className="thinking-status">
          <span className={`thinking-pulse ${isLive ? "live" : ""}`} />
          <span>Thinking Process</span>
        </div>
        <ChevronDownIcon size={14} className={`toggle-chevron ${expanded ? "open" : ""}`} />
      </div>
      {expanded && <div className="thinking-body">{content}</div>}
    </div>
  );
}

function parseBotMessage(text) {
  let currentText = text;

  // 1. Extract ALL <think>...</think> blocks (handles multi-turn thinking steps)
  let thinkContent = "";
  let isThinkingLive = false;

  const thinkRegex = /<think>([\s\S]*?)(?:<\/think>|$)/g;
  let match;
  while ((match = thinkRegex.exec(currentText)) !== null) {
    const chunk = match[1].trim();
    if (chunk) {
      if (thinkContent) thinkContent += "\n\n---\n\n";
      thinkContent += chunk;
    }
    if (!match[0].endsWith("</think>")) {
      isThinkingLive = true;
    }
  }
  currentText = currentText
    .replace(/<think>[\s\S]*?<\/think>/g, "")
    .replace(/<think>[\s\S]*$/g, "");

  // 2. Extract generated-file markers. Correlated TOOL_RESULT payloads JSON-escape their
  // contents, so run this once on the full message and again on each decoded result below.
  const fileMatches = [];
  const collectFileMarkers = (source) => {
    const fileRegex = /\[FILE_GENERATED\]([\s\S]*?)\[\/FILE_GENERATED\]\n?|\[FILE_GENERATED:([\s\S]*?)\]\n?/g;
    let fMatch;
    while ((fMatch = fileRegex.exec(source)) !== null) {
      try {
        const file = JSON.parse(fMatch[1] ?? fMatch[2]);
        const duplicate = fileMatches.some((item) => item?.path && item.path === file?.path);
        if (!duplicate) fileMatches.push(file);
      } catch {}
    }
  };
  collectFileMarkers(currentText);

  // 2b. Route chip emitted by the routing model: [ROUTE:{route, detail, confidence}]
  let routeInfo = null;
  const routeMatch = /\[ROUTE\]([\s\S]*?)\[\/ROUTE\]\n?|\[ROUTE:([\s\S]*?)\]\n?/.exec(currentText);
  if (routeMatch) {
    try { routeInfo = JSON.parse(routeMatch[1] ?? routeMatch[2]); } catch {}
  }

  // 2c. Pipeline stage chips from the master agent: [STAGE:{name, detail}] (in order)
  const stages = [];
  const stageRegex = /\[STAGE\]([\s\S]*?)\[\/STAGE\]\n?|\[STAGE:([\s\S]*?)\]\n?/g;
  let sMatch;
  while ((sMatch = stageRegex.exec(currentText)) !== null) {
    try { stages.push(JSON.parse(sMatch[1] ?? sMatch[2])); } catch {}
  }

  // 3. Parse native tool traces in order: TOOL_CALL -> TOOL_EXECUTING -> TOOL_RESULT
  const toolTraces = [];

  // TOOL_CALL: contains JSON {name, args}
  const toolCallRegex = /\[TOOL_CALL\]([\s\S]*?)\[\/TOOL_CALL\]\n?|\[TOOL_CALL:([\s\S]*?)\]\n?/g;
  let tMatch;
  while ((tMatch = toolCallRegex.exec(currentText)) !== null) {
    try {
      const payload = JSON.parse(tMatch[1] ?? tMatch[2]);
      toolTraces.push({ ...payload, id: typeof payload.id === "string" ? payload.id : null, status: "calling" });
    } catch {
      const raw = tMatch[1] ?? tMatch[2] ?? "";
      toolTraces.push({ name: raw.slice(0, 60), status: "calling" });
    }
  }

  // TOOL_EXECUTING: tool name, optionally correlated by call id
  const toolExecRegex = /\[TOOL_EXECUTING\]([\s\S]*?)\[\/TOOL_EXECUTING\]\n?|\[TOOL_EXECUTING:([^\]]+)\]\n?/g;
  let eMatch;
  while ((eMatch = toolExecRegex.exec(currentText)) !== null) {
    const raw = (eMatch[1] ?? eMatch[2] ?? "").trim();
    let id = null;
    let name = raw;
    try {
      const payload = JSON.parse(raw);
      if (payload && typeof payload === "object" && typeof payload.id === "string" && typeof payload.name === "string") {
        id = payload.id;
        name = payload.name;
      }
    } catch {}
    const existing = id
      ? toolTraces.find((t) => t.id === id)
      : toolTraces.slice().reverse().find((t) => t.name === name && t.status === "calling");
    if (existing) existing.status = "executing";
    else toolTraces.push({ id, name, status: "executing" });
  }

  // New markers carry the Rig call id so out-of-order tool completions cannot be attributed
  // to the wrong call. The text-only legacy format remains readable for old persisted chats.
  const toolResultRegex = /\[TOOL_RESULT\]([\s\S]*?)\[\/TOOL_RESULT\]\n?|\[TOOL_RESULT:([\s\S]*?)\]\n/g;
  let rMatch;
  while ((rMatch = toolResultRegex.exec(currentText)) !== null) {
    const raw = (rMatch[1] ?? rMatch[2] ?? "").trim();
    let id = null;
    let resultText = raw;
    try {
      const payload = JSON.parse(raw);
      if (payload && typeof payload === "object" && typeof payload.id === "string" && typeof payload.result === "string") {
        id = payload.id;
        resultText = payload.result;
      }
    } catch {}
    collectFileMarkers(resultText);
    const pendingTrace = id
      ? toolTraces.find((t) => t.id === id)
      : [...toolTraces].reverse().find((t) => t.result == null);
    if (pendingTrace) {
      pendingTrace.result = resultText;
      pendingTrace.status = /^\s*(error\b|failed\b|offline:|security breach blocked:)/i.test(resultText) ? "failed" : "done";
    } else {
      toolTraces.push({ id, name: "tool", status: "done", result: resultText });
    }
  }

  // 4. Detect raw JSON tool calls printed as code blocks in assistant text (fallback when model prints JSON instead of native call)
  const jsonToolCallRegex = /```(?:json)?\s*([\s\S]*?)\s*```/g;
  let rawJMatch;
  while ((rawJMatch = jsonToolCallRegex.exec(currentText)) !== null) {
    try {
      const parsed = JSON.parse(rawJMatch[1]);
      if (parsed.name && (parsed.args || parsed.parameters)) {
        toolTraces.push({
          name: parsed.name,
          args: parsed.args || parsed.parameters,
          status: "done",
          result: "[Notice] Tool call JSON was output in assistant text instead of native tool invocation.",
        });
      }
    } catch {}
  }

  // 5. Strip all stream markers from clean text
  const cleanText = currentText
    .replace(/\[FILE_GENERATED\][\s\S]*?\[\/FILE_GENERATED\]\n?/g, "")
    .replace(/\[ROUTE\][\s\S]*?\[\/ROUTE\]\n?/g, "")
    .replace(/\[STAGE\][\s\S]*?\[\/STAGE\]\n?/g, "")
    .replace(/\[TOOL_CALL\][\s\S]*?\[\/TOOL_CALL\]\n?/g, "")
    .replace(/\[TOOL_EXECUTING\][\s\S]*?\[\/TOOL_EXECUTING\]\n?/g, "")
    .replace(/\[TOOL_RESULT\][\s\S]*?\[\/TOOL_RESULT\]\n?/g, "")
    .replace(/\[FILE_GENERATED:[\s\S]*?\]\n?/g, "")
    .replace(/\[ROUTE:[\s\S]*?\]\n?/g, "")
    .replace(/\[STAGE:[\s\S]*?\]\n?/g, "")
    .replace(/\[TOOL_CALL:[\s\S]*?\]\n?/g, "")
    .replace(/\[TOOL_EXECUTING:[^\]]+\]\n?/g, "")
    .replace(/\[TOOL_RESULT:[\s\S]*?\]\n/g, "")
    .replace(/```(?:json)?\s*\{\s*"name"\s*:\s*"[^"]+"[\s\S]*?\}\s*```/g, "")
    .trim();

  return { thinkContent, isThinkingLive, fileMatches, toolTraces, cleanText, routeInfo, stages };
}

/* One step in the "Agent activity" timeline: routing, pipeline stages, and
   tool calls all render as the same primitive — dot, name, status, expandable
   details — so a complex agentic turn reads as one story. */
function ActivityItem({ icon: Icon, name, detail, status, args, result, live }) {
  const [expanded, setExpanded] = useState(false);
  const hasDetails = args || result;
  const statusLabel = status === "failed"
    ? "Failed"
    : status === "done" || status === "success"
      ? "Done"
      : status === "executing" || live
        ? "Running…"
        : status || "";
  const statusClass = status === "failed" ? "failed" : status === "done" || status === "success" ? "done" : "running";

  return (
    <li className={`activity-item ${statusClass}`}>
      <span className={`activity-dot ${live ? "pulse" : ""}`} aria-hidden="true">
        <Icon size={11} />
      </span>
      <div className="activity-main">
        <button
          type="button"
          className={`activity-row ${hasDetails ? "expandable" : ""}`}
          onClick={() => hasDetails && setExpanded(!expanded)}
          aria-expanded={hasDetails ? expanded : undefined}
        >
          <span className="activity-name">{name}</span>
          {detail && <span className="activity-detail">{detail}</span>}
          <span className={`activity-chip ${statusClass}`}>{statusLabel}</span>
          {hasDetails && (
            <ChevronDownIcon size={12} className={`activity-chevron ${expanded ? "open" : ""}`} />
          )}
        </button>
        {expanded && (
          <div className="activity-details">
            {args && (
              <div>
                <div className="tool-section-label">Arguments</div>
                <pre>{JSON.stringify(args, null, 2)}</pre>
              </div>
            )}
            {result && (
              <div>
                <div className="tool-section-label">Output</div>
                <pre className="tool-result-output">{result.length > 2000 ? result.slice(0, 2000) + "\n... (truncated)" : result}</pre>
              </div>
            )}
          </div>
        )}
      </div>
    </li>
  );
}

/* Groups every non-text step of an assistant turn into a single timeline:
   the routing decision, multi-agent pipeline stages, and tool calls. */
function ActivityTimeline({ routeInfo, stages, toolTraces, persistedToolCalls = [] }) {
  const persisted = toolTraces.length === 0 && persistedToolCalls.length > 0;
  const steps = persisted ? persistedToolCalls.length : toolTraces.length;
  const total = (routeInfo ? 1 : 0) + (stages.length || 0) + steps;
  if (total === 0) return null;
  const running = stages.length > 0 && !stages[stages.length - 1].done;
  return (
    <div className="activity">
      <div className="activity-head">
        <span>Agent activity</span>
        <small>{total} {total === 1 ? "step" : "steps"}{running ? " · in progress" : ""}</small>
      </div>
      <ol className="activity-list">
        {routeInfo && (
          <ActivityItem
            icon={CompassIcon}
            name={routeInfo.route}
            detail={routeInfo.detail}
            status="done"
          />
        )}
        {stages.map((st, idx) => {
          const terminal = st.name === "Done" || st.name === "Stopped";
          const isLast = idx === stages.length - 1;
          const isRunning = isLast && !terminal;
          return (
            <ActivityItem
              key={`stage-${idx}`}
              icon={st.name === "Stopped" ? BanIcon : LayersIcon}
              name={st.name}
              detail={st.detail}
              status={isRunning ? "executing" : "done"}
              live={isRunning}
            />
          );
        })}
        {persisted
          ? persistedToolCalls.map((call, idx) => (
              <ActivityItem
                key={`${call.called_at || "call"}-${idx}`}
                icon={WrenchIcon}
                name={call.name}
                args={call.input_args}
                result={call.output_result}
                status={call.status === "failed" ? "failed" : "done"}
              />
            ))
          : toolTraces.map((t, idx) => (
              <ActivityItem
                key={idx}
                icon={WrenchIcon}
                name={t.name}
                args={t.args}
                result={t.result}
                status={t.status}
              />
            ))}
      </ol>
    </div>
  );
}

function MessageBubble({ msg, streaming, persistedToolCalls = [], index = 0 }) {
  if (msg.role === "user") {
    return (
      <div className="turn user" style={{ "--i": Math.min(index, 8) }}>
        <div className="user-row">
          <div className="user-bubble">{msg.text}</div>
        </div>
      </div>
    );
  }

  const { thinkContent, isThinkingLive, fileMatches, toolTraces, cleanText, routeInfo, stages } =
    parseBotMessage(msg.text || "");
  const stagesWithDone = stages.map((st, i) => ({
    ...st,
    done: i < stages.length - 1 || st.name === "Done" || st.name === "Stopped",
  }));

  return (
    <div className="turn bot" style={{ "--i": Math.min(index, 8) }}>
      <div className="turn-gutter">
        <div className="turn-avatar"><LogoIcon size={14} /></div>
      </div>
      <div className="turn-body">
        <div className="turn-head">
          <span className="turn-model">{msg.model || "Atlas"}</span>
          {streaming && (
            <span className="turn-live"><span className="live-dot" />Generating</span>
          )}
        </div>

        {/* 1. Thinking Accordion */}
        {thinkContent && (
          <ThinkingSection content={thinkContent} isLive={isThinkingLive} />
        )}

        {/* 2. Routing + pipeline + tool traces as one timeline */}
        <ActivityTimeline
          routeInfo={routeInfo}
          stages={stagesWithDone}
          toolTraces={toolTraces}
          persistedToolCalls={persistedToolCalls}
        />

        {/* 3. Main Assistant Response */}
        {msg.text === "" ? (
          <div className="typing-dots">
            <span />
            <span />
            <span />
          </div>
        ) : (
          cleanText && (
            <div className={`msg-text ${streaming ? "streaming" : ""}`}>
              <BotMessage text={cleanText} />
            </div>
          )
        )}

        {/* 4. Generated File Cards */}
        {fileMatches.length > 0 && (
          <div className="generated-files-container">
            {fileMatches.map((file, idx) => (
              <FileCard key={idx} file={file} />
            ))}
          </div>
        )}

        {/* Copy Action */}
        {msg.text && !msg.text.startsWith("Error:") && (
          <MsgCopyAction cleanText={cleanText} fullText={msg.text} />
        )}
      </div>
    </div>
  );
}

/* Copy button with success feedback: icon swap + .copied state, then revert. */
function MsgCopyAction({ cleanText, fullText }) {
  const [copied, setCopied] = useState(false);
  const copy = () => {
    navigator.clipboard?.writeText(cleanText || fullText);
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  };
  return (
    <div className="msg-actions">
      <button
        className={`msg-action ${copied ? "copied" : ""}`}
        onClick={copy}
        title={copied ? "Copied" : "Copy response text"}
        aria-label={copied ? "Response copied" : "Copy response text"}
      >
        {copied ? <CheckIcon size={13} /> : <CopyIcon size={13} />}
      </button>
    </div>
  );
}

export default memo(MessageBubble);
