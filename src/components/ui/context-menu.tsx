import { useEffect, useRef, useState } from "react";

export interface ContextMenuItem {
  label: string;
  checked?: boolean;
  onClick: () => void;
}

export interface ContextMenuGroup {
  label: string;
  items: ContextMenuItem[];
}

interface ContextMenuProps {
  x: number;
  y: number;
  groups: ContextMenuGroup[];
  onClose: () => void;
}

export function ContextMenu({ x, y, groups, onClose }: ContextMenuProps) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ top: y, left: x });

  useEffect(() => {
    if (!ref.current) return;
    const rect = ref.current.getBoundingClientRect();
    let left = x;
    let top = y;
    if (left + rect.width > window.innerWidth) left = window.innerWidth - rect.width - 4;
    if (top + rect.height > window.innerHeight) top = window.innerHeight - rect.height - 4;
    if (left < 0) left = 4;
    if (top < 0) top = 4;
    setPos({ top, left });
  }, [x, y]);

  useEffect(() => {
    function handleMouseDown(e: MouseEvent) {
      if (ref.current && !ref.current.contains(e.target as Node)) onClose();
    }
    function handleKeyDown(e: KeyboardEvent) {
      if (e.key === "Escape") onClose();
    }
    document.addEventListener("mousedown", handleMouseDown);
    document.addEventListener("keydown", handleKeyDown);
    return () => {
      document.removeEventListener("mousedown", handleMouseDown);
      document.removeEventListener("keydown", handleKeyDown);
    };
  }, [onClose]);

  return (
    <div
      ref={ref}
      className="fixed z-[150] bg-surface-primary border border-border rounded-lg shadow-2xl py-1 min-w-[180px]"
      style={{ top: pos.top, left: pos.left }}
    >
      {groups.map((group, gi) => (
        <div key={group.label}>
          {gi > 0 && <div className="my-1 border-t border-border/60" />}
          <p className="px-3 pt-1.5 pb-0.5 text-[10px] uppercase tracking-wider text-content-secondary/60 font-medium select-none">
            {group.label}
          </p>
          {group.items.map((item) => (
            <button
              key={item.label}
              type="button"
              onClick={() => {
                item.onClick();
                onClose();
              }}
              className="w-full flex items-center gap-2 px-3 py-1.5 text-xs text-content-primary hover:bg-surface-tertiary transition-colors text-left"
            >
              <span className="w-4 text-center text-content-secondary/70">
                {item.checked ? "✓" : ""}
              </span>
              {item.label}
            </button>
          ))}
        </div>
      ))}
    </div>
  );
}
