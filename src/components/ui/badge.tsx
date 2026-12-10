import type { ReactNode } from "react";
import { cn } from "../../lib/utils";

const tones = {
  neutral: "bg-paper text-muted",
  warn: "bg-[#f6e4c4] text-amber",
  miss: "bg-[#f8e4c8] text-[#8a4b12]",
  good: "bg-[#e3f2e8] text-moss",
};

export function Badge({
  children,
  tone = "neutral",
}: {
  children: ReactNode;
  tone?: keyof typeof tones;
}) {
  return (
    <span className={cn("inline-flex items-center rounded-full px-2 py-0.5 text-[11px] font-medium", tones[tone])}>
      {children}
    </span>
  );
}
