import { memo, lazy, Suspense, useState } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { CheckIcon, CopyIcon } from "./icons.jsx";
import { invoke } from "@tauri-apps/api/core";

/*
 * Syntax highlighting — lazy-loaded Prism *light* build (react-syntax-highlighter).
 * Only common languages are registered (~10x smaller than the full build);
 * unknown languages safely fall back to plain text. The chunk is fetched on
 * first code block render, keeping first paint fast.
 */
const Highlighter = lazy(async () => {
  const [
    { default: PrismLight },
    { default: javascript },
    { default: jsx },
    { default: typescript },
    { default: tsx },
    { default: python },
    { default: bash },
    { default: json },
    { default: rust },
    { default: markup },
    { default: css },
    { default: sql },
    { default: markdown },
    { default: oneDark },
  ] = await Promise.all([
    import("react-syntax-highlighter/dist/esm/prism-light"),
    import("react-syntax-highlighter/dist/esm/languages/prism/javascript"),
    import("react-syntax-highlighter/dist/esm/languages/prism/jsx"),
    import("react-syntax-highlighter/dist/esm/languages/prism/typescript"),
    import("react-syntax-highlighter/dist/esm/languages/prism/tsx"),
    import("react-syntax-highlighter/dist/esm/languages/prism/python"),
    import("react-syntax-highlighter/dist/esm/languages/prism/bash"),
    import("react-syntax-highlighter/dist/esm/languages/prism/json"),
    import("react-syntax-highlighter/dist/esm/languages/prism/rust"),
    import("react-syntax-highlighter/dist/esm/languages/prism/markup"),
    import("react-syntax-highlighter/dist/esm/languages/prism/css"),
    import("react-syntax-highlighter/dist/esm/languages/prism/sql"),
    import("react-syntax-highlighter/dist/esm/languages/prism/markdown"),
    import("react-syntax-highlighter/dist/esm/styles/prism/one-dark"),
  ]);

  [javascript, jsx, typescript, tsx, python, bash, json, rust, markup, css, sql, markdown].forEach(
    (lang) => PrismLight.registerLanguage(lang.displayName, lang)
  );

  // Common short aliases for the registered languages
  PrismLight.alias("javascript", ["js", "mjs", "cjs", "node"]);
  PrismLight.alias("typescript", ["ts"]);
  PrismLight.alias("python", ["py", "python3"]);
  PrismLight.alias("bash", ["sh", "shell", "zsh", "console"]);
  PrismLight.alias("markup", ["html", "xml", "svg"]);
  PrismLight.alias("markdown", ["md"]);
  PrismLight.alias("markup", "plaintext");
  PrismLight.alias("markup", "text");

  const Component = (props) => <PrismLight {...props} style={props.style ?? oneDark} />;
  return { default: Component };
});

function CodeBlock({ language, code }) {
  const [copied, setCopied] = useState(false);
  const copy = () => {
    navigator.clipboard?.writeText(code);
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  };
  return (
    <div className="code-block">
      <div className="code-block-header">
        <span className="code-block-lang">{language || "code"}</span>
        <button
          className={`code-block-copy ${copied ? "copied" : ""}`}
          onClick={copy}
          title={copied ? "Copied" : "Copy code"}
          aria-label={copied ? "Code copied" : "Copy code"}
        >
          {copied ? <CheckIcon size={13} /> : <CopyIcon size={13} />}
        </button>
      </div>
      <div className="code-block-body">
        <Suspense fallback={<pre className="code-fallback"><code>{code}</code></pre>}>
          <Highlighter
            language={language || "text"}
            PreTag="div"
            customStyle={{
              margin: 0,
              borderRadius: 0,
              background: "transparent",
              fontSize: "12.5px",
              padding: "12px 14px",
            }}
            codeTagProps={{
              style: {
                fontFamily: "var(--font-mono)",
              },
            }}
          >
            {code}
          </Highlighter>
        </Suspense>
      </div>
    </div>
  );
}

function MarkedText({ text }) {
  return (
    <div className="markdown-body">
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        components={{
          pre({ children }) {
            return <>{children}</>;
          },
          table({ node, children, ...props }) {
            // Wide tables scroll inside a rounded card instead of stretching the column.
            return <div className="table-scroll"><table {...props}>{children}</table></div>;
          },
          a({ href = "", children, ...props }) {
            const safe = /^https?:\/\//i.test(href);
            return safe ? (
              <a {...props} href={href} target="_blank" rel="noopener noreferrer"
                onClick={(event) => { event.preventDefault(); invoke("open_external_url", { url: href }).catch(() => {}); }}>
                {children}
              </a>
            ) : <span>{children}</span>;
          },
          code({ className, children, ...props }) {
            const match = /language-(\w+)/.exec(className || "");
            const codeStr = String(children).replace(/\n$/, "");
            if (match || codeStr.includes("\n")) {
              return <CodeBlock language={match?.[1] || ""} code={codeStr} />;
            }
            return <code className="inline-code" {...props}>{children}</code>;
          },
        }}
      >
        {text}
      </ReactMarkdown>
    </div>
  );
}

function BotMessage({ text }) {
  if (!text) return null;
  if (text.startsWith("Error:")) {
    return <div className="msg-error-block">{text}</div>;
  }
  const errorIdx = text.lastIndexOf("\n\nError:");
  if (errorIdx !== -1) {
    return (
      <>
        <MarkedText text={text.slice(0, errorIdx)} />
        <div className="msg-error-block">{text.slice(errorIdx)}</div>
      </>
    );
  }
  return <MarkedText text={text} />;
}

const MemoizedMarkedText = memo(MarkedText);
const MemoizedBotMessage = memo(BotMessage);

export { CodeBlock, MemoizedMarkedText as MarkedText, MemoizedBotMessage as BotMessage };
