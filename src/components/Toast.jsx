import { useEffect, useRef, useState } from "react";
import { XCircleIcon, CheckCircleIcon, InfoIcon } from "./icons.jsx";

/*
 * Toast with entrance animation, a 4s scaleX self-dismiss progress bar and
 * an animated exit: `dismiss()` plays the .leaving CSS animation, then the
 * host's removeToast unmounts it.
 */
const EXIT_MS = 200;

export default function Toast({ message, type, onClose }) {
  const [leaving, setLeaving] = useState(false);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  const closingRef = useRef(false);

  const dismiss = () => {
    if (closingRef.current) return;
    closingRef.current = true;
    setLeaving(true);
    setTimeout(() => onCloseRef.current(), EXIT_MS);
  };

  useEffect(() => {
    const t = setTimeout(dismiss, 4000);
    return () => clearTimeout(t);
  }, []);

  const Icon =
    type === "error" ? XCircleIcon : type === "success" ? CheckCircleIcon : InfoIcon;

  return (
    <div
      className={`toast toast-${type} ${leaving ? "leaving" : ""}`}
      onClick={dismiss}
      role="status"
    >
      <Icon size={15} />
      <span>{message}</span>
      <span className="toast-progress" aria-hidden="true" />
    </div>
  );
}
