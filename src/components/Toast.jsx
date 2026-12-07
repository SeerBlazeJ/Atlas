import { useEffect } from "react";
import { XCircleIcon, CheckCircleIcon, InfoIcon } from "./icons.jsx";

export default function Toast({ message, type, onClose }) {
  useEffect(() => {
    const t = setTimeout(onClose, 4000);
    return () => clearTimeout(t);
  }, [onClose]);

  const Icon =
    type === "error" ? XCircleIcon : type === "success" ? CheckCircleIcon : InfoIcon;

  return (
    <div className={`toast toast-${type}`} onClick={onClose}>
      <Icon size={15} />
      <span>{message}</span>
    </div>
  );
}
