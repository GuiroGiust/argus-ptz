import { useEffect, useRef, useState } from "react";

export function useOperatorIdle(idleTimeoutMs = 30000): boolean {
  const [isIdle, setIsIdle] = useState(false);
  const lastActivityRef = useRef(Date.now());

  useEffect(() => {
    const markActive = () => {
      lastActivityRef.current = Date.now();
      setIsIdle(false);
    };

    const onMove = () => {
      if (Date.now() - lastActivityRef.current < 1000) return;
      markActive();
    };

    window.addEventListener("pointerdown", markActive);
    window.addEventListener("keydown", markActive);
    window.addEventListener("wheel", markActive);
    window.addEventListener("mousemove", onMove);

    const interval = setInterval(() => {
      if (Date.now() - lastActivityRef.current > idleTimeoutMs) {
        setIsIdle(true);
      }
    }, 1000);

    return () => {
      window.removeEventListener("pointerdown", markActive);
      window.removeEventListener("keydown", markActive);
      window.removeEventListener("wheel", markActive);
      window.removeEventListener("mousemove", onMove);
      clearInterval(interval);
    };
  }, [idleTimeoutMs]);

  return isIdle;
}
