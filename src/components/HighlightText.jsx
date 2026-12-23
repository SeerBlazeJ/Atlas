/*
 * Renders text with case-insensitive `query` matches wrapped in <mark>.
 * Plain-string highlighting only — never applied to markdown content.
 */
export default function HighlightText({ text, query }) {
  const str = String(text ?? "");
  const q = String(query ?? "").trim();
  if (!q) return str;
  const lower = str.toLowerCase();
  const ql = q.toLowerCase();
  const parts = [];
  let i = 0;
  let found = false;
  for (;;) {
    const hit = lower.indexOf(ql, i);
    if (hit === -1) {
      parts.push(str.slice(i));
      break;
    }
    found = true;
    if (hit > i) parts.push(str.slice(i, hit));
    parts.push(
      <mark className="search-hit" key={hit}>
        {str.slice(hit, hit + q.length)}
      </mark>
    );
    i = hit + q.length;
  }
  return found ? parts : str;
}
