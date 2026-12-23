import { useEffect, useRef, useState } from "react";
import { LogoIcon, CheckIcon } from "./icons.jsx";

/*
 * SessionLock — the logout transition screen. It is ONLY shown after the real
 * `auth_logout` invoke has been kicked off, and its success state appears only
 * once that call resolves: the progress bar is indeterminate while the
 * invalidation is in flight (we cannot know its duration, so we never fake a
 * determinate percentage), then a success check plays and the workspace swaps
 * to the auth screen. Minimum display time keeps the success beat readable
 * without delaying anything meaningful (the session is already gone).
 */
const MIN_SUCCESS_MS = 650;

export default function SessionLock({ username, done, onFinished }) {
  // `done`: the invalidation result — null while in flight, true on success.
  const [successShown, setSuccessShown] = useState(false);
  const onFinishedRef = useRef(onFinished);
  onFinishedRef.current = onFinished;

  useEffect(() => {
    if (done !== true) return;
    setSuccessShown(true);
  }, [done]);

  // Separate effect for the hand-off timer: if it lived with the state flip
  // above, the deps change would clear its own timeout before it fired.
  useEffect(() => {
    if (!successShown) return undefined;
    const t = setTimeout(() => onFinishedRef.current(), MIN_SUCCESS_MS);
    return () => clearTimeout(t);
  }, [successShown]);

  return (
    <div className={`session-lock ${successShown ? "done" : ""}`} role="status" aria-live="polite">
      <div className="lock-card">
        <span className="lock-logo anim-scale-in" aria-hidden="true">
          <LogoIcon size={26} />
        </span>
        <div className="lock-copy" key={successShown ? "done" : "working"}>
          {successShown ? (
            <>
              <strong className="anim-fade-up">Workspace locked</strong>
              <small className="anim-fade-up" style={{ animationDelay: "60ms" }}>
                See you soon, {username || "friend"}.
              </small>
            </>
          ) : (
            <>
              <strong>Locking your workspace…</strong>
              <small>Invalidating the session and closing local access.</small>
            </>
          )}
        </div>
        {successShown ? (
          <span className="lock-success anim-success" aria-hidden="true">
            <CheckIcon size={16} className="anim-draw" />
          </span>
        ) : (
          <span className="lock-bar" aria-hidden="true"><i /></span>
        )}
      </div>
    </div>
  );
}
