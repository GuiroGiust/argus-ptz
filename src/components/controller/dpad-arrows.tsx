interface DpadArrowsProps {
  nibble: number;
  logicalMin?: number;
  logicalMax?: number;
}

export function DpadArrows({ nibble, logicalMin = 0, logicalMax = 7 }: DpadArrowsProps) {
  const idle = nibble < logicalMin || nibble > logicalMax;
  const adjusted = idle ? 0 : nibble - logicalMin;
  const up = !idle && (adjusted === 0 || adjusted === 1 || adjusted === 7);
  const right = !idle && adjusted >= 1 && adjusted <= 3;
  const down = !idle && adjusted >= 3 && adjusted <= 5;
  const left = !idle && adjusted >= 5 && adjusted <= 7;

  function Arrow({ dir, active }: { dir: "up" | "right" | "down" | "left"; active: boolean }) {
    const paths: Record<string, string> = {
      up: "M12 4L5 12h14z",
      right: "M20 12L12 5v14z",
      down: "M12 20L5 12h14z",
      left: "M4 12L12 5v14z",
    };
    const cx = dir === "left" ? 4 : dir === "right" ? 20 : 12;
    const cy = dir === "up" ? 4 : dir === "down" ? 20 : 12;
    return (
      <div
        className={[
          "w-8 h-8 flex items-center justify-center rounded transition-all duration-100",
          active ? "drop-shadow-[0_0_6px_rgba(34,197,94,0.6)]" : "",
        ].join(" ")}
        style={{
          gridArea: dir,
        }}
      >
        <svg viewBox="0 0 24 24" className="w-6 h-6" style={{ transform: `translate(${12 - cx}px, ${12 - cy}px)` }}>
          <path
            d={paths[dir]}
            fill={active ? "#22c55e" : "#4b5563"}
            className="transition-colors duration-100"
          />
        </svg>
      </div>
    );
  }

  return (
    <div
      className="grid grid-cols-3 grid-rows-3 gap-1 w-[96px] h-[96px] mx-auto mb-2 select-none"
      style={{
        gridTemplateAreas: `
          ". up ."
          "left . right"
          ". down ."
        `,
      }}
    >
      <Arrow dir="up" active={up} />
      <Arrow dir="right" active={right} />
      <Arrow dir="down" active={down} />
      <Arrow dir="left" active={left} />
    </div>
  );
}
