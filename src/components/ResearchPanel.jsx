import { invoke } from "@tauri-apps/api/core";
import { ExternalLinkIcon, SearchIcon } from "./icons.jsx";

function parseSources(summary) {
  const seen = new Set();
  const sources = [];
  for (const rawLine of String(summary || "").split(/\r?\n/)) {
    const line = rawLine.trim().replace(/^[-*•]\s*/, "");
    if (!line) continue;

    // Stored summaries are emitted as `Title (https://example.com/...)` by the
    // Phase 2 research/pipeline code. The fallback also accepts a bare URL.
    const match = line.match(/^(.*?)\s*\((https?:\/\/[^\s)]+)\)\s*$/i);
    const urlMatch = line.match(/https?:\/\/[^\s)<>]+/i);
    const url = (match?.[2] || urlMatch?.[0] || "").replace(/[),.;]+$/, "");
    if (!url) continue;

    try {
      const parsed = new URL(url);
      if (parsed.protocol !== "http:" && parsed.protocol !== "https:") continue;
      const normalized = parsed.href;
      if (seen.has(normalized)) continue;
      seen.add(normalized);
      const title = (match?.[1] || line.replace(urlMatch?.[0] || url, "").trim() || parsed.hostname)
        .replace(/[()]+/g, "") || parsed.hostname;
      sources.push({ title, url: normalized, host: parsed.hostname });
    } catch {
      // Ignore malformed source URLs rather than rendering unsafe hrefs.
    }
  }
  return sources;
}

function formatTime(value) {
  if (!value) return "";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "";
  return date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

export default function ResearchPanel({ chatId, researchQueries = [] }) {
  return (
    <aside className="research-panel" aria-label="Research in this chat">
      <div className="research-panel-header">
        <SearchIcon size={16} />
        <div>
          <h2>Research</h2>
          <span>Sources collected in this chat</span>
        </div>
        {researchQueries.length > 0 && (
          <span className="research-count">{researchQueries.length}</span>
        )}
      </div>

      <div className="research-panel-content">
        {!chatId ? (
          <div className="research-panel-empty">Research sources will appear here when Atlas searches the web.</div>
        ) : researchQueries.length === 0 ? (
          <div className="research-panel-empty">No research queries recorded for this chat yet.</div>
        ) : (
          researchQueries.map((record, index) => {
            const sources = parseSources(record.summary);
            return (
              <section className="research-query-card" key={`${record.timestamp || "query"}-${index}`}>
                <div className="research-query-meta">
                  <span>SEARCH {index + 1}</span>
                  <time>{formatTime(record.timestamp)}</time>
                </div>
                <h3 className="research-query-title">{record.query_text || "Web research"}</h3>
                {sources.length > 0 ? (
                  <ul className="research-source-list">
                    {sources.map((source) => (
                      <li key={source.url}>
                        <a
                          className="research-source-link"
                          href={source.url}
                          target="_blank"
                          rel="noopener noreferrer"
                          title={source.url}
                          onClick={(event) => { event.preventDefault(); invoke("open_external_url", { url: source.url }).catch(() => {}); }}
                        >
                          <span>{source.title}</span>
                          <ExternalLinkIcon size={12} />
                        </a>
                        <span className="research-source-host">{source.host}</span>
                      </li>
                    ))}
                  </ul>
                ) : (
                  <p className="research-no-links">No source links were returned for this search.</p>
                )}
              </section>
            );
          })
        )}
      </div>
    </aside>
  );
}
