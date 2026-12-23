import { useEffect, useState } from "react";

/*
 * Keeps a conditionally-rendered surface (drawer, modal) mounted for
 * `duration` ms after its `open` flag flips false, so its CSS exit
 * transition can play before React removes it. Enter animations run on
 * mount; exits run as transitions. Pure CSS — no animation library.
 */
export function useDelayedUnmount(open, duration = 340) {
  const [mounted, setMounted] = useState(open);
  useEffect(() => {
    if (open) {
      setMounted(true);
      return undefined;
    }
    const t = setTimeout(() => setMounted(false), duration);
    return () => clearTimeout(t);
  }, [open, duration]);
  return mounted;
}
