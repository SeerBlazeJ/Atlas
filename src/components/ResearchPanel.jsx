import { useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ExternalLinkIcon, SearchIcon, ChevronRightIcon } from "./icons.jsx";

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

/*
 * Research dossier — a toggleable right rail that collects every web query
 * and its sources for the open chat. Numbered cards, letter-tile hosts,
 * and a client-side filter over queries and sources.
 */
export default function ResearchPanel({ chatId, researchQueries = [], onClose }) {
  const [filter, setFilter] = useState("");
  const shownQueries = useMemo(() => {
    const q = filter.trim().toLowerCase();
    if (!q) return researchQueries;
    return researchQueries.filter((record) => {
      if (String(record.query_text || "").toLowerCase().includes(q)) return true;
      return parseSources(record.summary).some(
        (s) => s.title.toLowerCase().includes(q) || s.host.toLowerCase().includes(q)
      );
    });
  }, [researchQueries, filter]);

  return (
    <aside className="dossier" aria-label="Research in this chat">
      <div className="dossier-head">
        <div className="dossier-title">
          <span className="auth-eyebrow">Research dossier</span>
          <h2>Sources</h2>
          <small>Collected in this chat</small>
        </div>
        {researchQueries.length > 0 && <span className="dossier-count">{researchQueries.length}</span>}
        <button
          type="button"
          className="dossier-close"
          onClick={onClose}
          title="Close research panel"
          aria-label="Close research panel"
        >
          <ChevronRightIcon size={15} />
        </button>
      </div>

      {researchQueries.length > 3 && (
        <div className="dossier-filter">
          <SearchIcon size={12} />
          <input
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            placeholder="Filter queries and sources…"
            aria-label="Filter research queries and sources"
          />
        </div>
      )}

      <div className="dossier-body">
        {!chatId ? (
          <div className="dossier-empty">
            <span className="dossier-empty-icon"><SearchIcon size={20} sw={1.5} /></span>
            <strong>No research yet</strong>
            <small>When Atlas searches the web in this chat, every query and source lands here.</small>
          </div>
        ) : researchQueries.length === 0 ? (
          <div className="dossier-empty">
            <span className="dossier-empty-icon"><SearchIcon size={20} sw={1.5} /></span>
            <strong>Nothing collected yet</strong>
            <small>No research queries have been recorded for this chat.</small>
          </div>
        ) : shownQueries.length === 0 ? (
          <div className="dossier-empty">
            <strong>No matches for “{filter}”</strong>
            <small>Try a different word, or clear the filter.</small>
          </div>
        ) : (
          shownQueries.map((record, index) => {
            const sources = parseSources(record.summary);
            return (
              <section className="dossier-card" key={`${record.timestamp || "query"}-${index}`}>
                <div className="dossier-card-head">
                  <span className="dossier-num">{String(index + 1).padStart(2, "0")}</span>
                  <time>{formatTime(record.timestamp)}</time>
                </div>
                <h3 className="dossier-query">{record.query_text || "Web research"}</h3>
                {sources.length > 0 ? (
                  <ul className="dossier-sources">
                    {sources.map((source) => (
                      <li key={source.url}>
                        <span className="source-tile" aria-hidden="true">{(source.host || "?").replace(/^www\./, "").charAt(0).toUpperCase()}</span>
                        <div className="source-info">
                          <a
                            className="research-source-link"
                            href={source.url}
                            target="_blank"
                            rel="noopener noreferrer"
                            title={source.url}
                            onClick={(event) => { event.preventDefault(); invoke("open_external_url", { url: source.url }).catch(() => {}); }}
                          >
                            {source.title}
                            <ExternalLinkIcon size={11} />
                          </a>
                          <small>{source.host}</small>
                        </div>
                      </li>
                    ))}
                  </ul>
                ) : (
                  <p className="dossier-no-links">No source links were returned for this search.</p>
                )}
              </section>
            );
          })
        )}
      </div>
    </aside>
  );
}
