import { useEffect, useRef } from "react";
import { useDelayedUnmount } from "../hooks/useDelayedUnmount.js";
import { useFocusTrap } from "../hooks/useFocusTrap.js";
import { AlertTriangleIcon } from "./icons.jsx";

/*
 * ConfirmDialog — the app's single destructive-action confirmation surface
 * (logout, and reusable for future destructive flows). Scale+fade entrance,
 * ease-in exit, frosted dim backdrop, focus trap, Escape cancels. The busy
 * state disables both buttons and hides cancel so an in-flight action can
 * neither be double-fired nor escaped.
 */
export default function ConfirmDialog({
  open,
  title,
  body,
  confirmLabel = "Confirm",
  cancelLabel = "Cancel",
  danger = true,
  busy = false,
  onConfirm,
  onCancel,
}) {
  const mounted = useDelayedUnmount(open, 220);
  const dialogRef = useRef(null);
  useFocusTrap(dialogRef, mounted && open);

  useEffect(() => {
    if (!open || busy) return undefined;
    const onKey = (event) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        onCancel();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, busy, onCancel]);

  if (!mounted) return null;

  return (
    <div
      className={`dialog-backdrop ${open ? "open" : ""}`}
      onMouseDown={(e) => e.target === e.currentTarget && !busy && onCancel()}
    >
      <section
        ref={dialogRef}
        className={`confirm-dialog ${open ? "open" : ""}`}
        role={danger ? "alertdialog" : "dialog"}
        aria-modal="true"
        aria-labelledby="confirm-title"
        aria-describedby="confirm-body"
        tabIndex={-1}
      >
        <span className={`confirm-icon ${danger ? "danger" : "accent"}`} aria-hidden="true">
          <AlertTriangleIcon size={19} />
        </span>
        <h2 id="confirm-title">{title}</h2>
        <p id="confirm-body">{body}</p>
        <div className="confirm-actions">
          <button type="button" className="confirm-cancel" onClick={onCancel} disabled={busy}>
            {cancelLabel}
          </button>
          <button
            type="button"
            className={`confirm-accept ${danger ? "danger" : "accent"}`}
            onClick={onConfirm}
            disabled={busy}
            aria-busy={busy}
          >
            {busy && <span className="btn-spinner" aria-hidden="true" />}
            {busy ? "Signing out…" : confirmLabel}
          </button>
        </div>
      </section>
    </div>
  );
}
