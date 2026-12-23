import { useEffect, useRef } from "react";

/*
 * Focus trap for modal surfaces (settings console, planner, confirm dialogs).
 * While `active`, Tab/Shift+Tab cycle within `ref`, the first focusable element
 * receives focus on activation, and focus returns to the previously focused
 * element on deactivate. No timers, no leaks: one keydown listener per active
 * modal, removed on cleanup.
 */
const FOCUSABLE = [
  "a[href]",
  "button:not([disabled])",
  "input:not([disabled])",
  "select:not([disabled])",
  "textarea:not([disabled])",
  '[tabindex]:not([tabindex="-1"])',
].join(",");

export function useFocusTrap(ref, active) {
  const restoreRef = useRef(null);

  useEffect(() => {
    if (!active) return undefined;
    restoreRef.current = document.activeElement;

    const focusFirst = () => {
      const node = ref.current;
      if (!node) return;
      // Prefer the dialog container itself (tabIndex=-1) so opening a dialog
      // never paints a focus ring on an inner control; Tab still cycles within.
      if (node.getAttribute("tabindex") === "-1") {
        node.focus({ preventScroll: true });
        return;
      }
      const target = node.querySelector(FOCUSABLE) || node;
      if (target.focus) target.focus({ preventScroll: true });
    };
    // Wait a frame so the surface is in the DOM and laid out.
    const raf = requestAnimationFrame(focusFirst);

    const onKeyDown = (event) => {
      if (event.key !== "Tab") return;
      const node = ref.current;
      if (!node) return;
      const items = [...node.querySelectorAll(FOCUSABLE)].filter(
        (el) => el.offsetParent !== null || el === document.activeElement
      );
      if (items.length === 0) {
        event.preventDefault();
        node.focus?.({ preventScroll: true });
        return;
      }
      const first = items[0];
      const last = items[items.length - 1];
      const current = document.activeElement;
      if (event.shiftKey && (current === first || !node.contains(current))) {
        event.preventDefault();
        last.focus({ preventScroll: true });
      } else if (!event.shiftKey && (current === last || !node.contains(current))) {
        event.preventDefault();
        first.focus({ preventScroll: true });
      }
    };

    document.addEventListener("keydown", onKeyDown, true);
    return () => {
      cancelAnimationFrame(raf);
      document.removeEventListener("keydown", onKeyDown, true);
      const restore = restoreRef.current;
      if (restore && typeof restore.focus === "function") {
        restore.focus({ preventScroll: true });
      }
    };
  }, [active, ref]);
}

export default useFocusTrap;
