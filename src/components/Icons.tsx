// Inline stroke icons (24px grid, 1.75 stroke) so the app ships no icon font.
import { useIcon } from "../iconStore";

const base = {
  viewBox: "0 0 24 24",
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1.75,
  strokeLinecap: "round" as const,
  strokeLinejoin: "round" as const,
  "aria-hidden": true,
};
type P = { className?: string };

export const AppMark = (p: P) => (
  <svg {...base} className={p.className}>
    <rect x="3" y="4" width="18" height="16" rx="3" />
    <path d="M7 15l3-4 3 2 4-5" />
  </svg>
);
export const ListIcon = () => (
  <svg {...base}>
    <path d="M8 6h13M8 12h13M8 18h13M3.5 6h.01M3.5 12h.01M3.5 18h.01" />
  </svg>
);
export const ChartIcon = () => (
  <svg {...base}>
    <path d="M3 3v18h18" />
    <path d="M7 15l4-4 3 3 5-6" />
  </svg>
);
export const RocketIcon = () => (
  <svg {...base}>
    <path d="M5 15c-1.5 1.5-2 5-2 5s3.5-.5 5-2" />
    <path d="M9 15l-3-3c1-4 4.5-8 12-9-1 7.5-5 11-9 12z" />
    <circle cx="14.5" cy="9.5" r="1.5" />
  </svg>
);
export const UsersIcon = () => (
  <svg {...base}>
    <circle cx="9" cy="8" r="3.5" />
    <path d="M2.5 20c.8-3.5 3.4-5.5 6.5-5.5s5.7 2 6.5 5.5" />
    <path d="M16 4.5a3.5 3.5 0 0 1 0 7M18 14.8c1.8.8 3 2.6 3.5 5.2" />
  </svg>
);
export const DetailsIcon = () => (
  <svg {...base}>
    <rect x="3" y="4" width="18" height="16" rx="2" />
    <path d="M3 9h18M9 9v11" />
  </svg>
);
export const ServicesIcon = () => (
  <svg {...base}>
    <circle cx="12" cy="12" r="3" />
    <path d="M12 2v3M12 19v3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M2 12h3M19 12h3M4.9 19.1L7 17M17 7l2.1-2.1" />
  </svg>
);
export const FanIcon = () => (
  <svg {...base}>
    <circle cx="12" cy="12" r="1.8" />
    <path d="M12 10.2C11 6 12.5 3 15 3c2 0 2.5 2.5.5 4.5L13.6 9.4" />
    <path d="M13.8 12c4.2-1 7.2.5 7.2 3 0 2-2.5 2.5-4.5.5l-1.9-1.9" />
    <path d="M12 13.8c1 4.2-.5 7.2-3 7.2-2 0-2.5-2.5-.5-4.5l1.9-1.9" />
    <path d="M10.2 12C6 13 3 11.5 3 9c0-2 2.5-2.5 4.5-.5l1.9 1.9" />
  </svg>
);
export const GaugeIcon = () => (
  <svg {...base}>
    <path d="M4 18a9 9 0 1 1 16 0" />
    <path d="M12 14l4-5" />
    <circle cx="12" cy="14" r="1" />
  </svg>
);
export const GamepadIcon = () => (
  <svg {...base}>
    <path d="M6 8h12a4 4 0 0 1 4 4v1a4 4 0 0 1-7 2.6l-.6-.6H9.6l-.6.6A4 4 0 0 1 2 13v-1a4 4 0 0 1 4-4z" />
    <path d="M7 11v3M5.5 12.5h3M16 12h.01M18 13.5h.01" />
  </svg>
);
export const SettingsIcon = () => (
  <svg {...base}>
    <path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12M20 18h0" />
    <circle cx="16" cy="6" r="2" />
    <circle cx="10" cy="12" r="2" />
    <circle cx="18" cy="18" r="2" />
  </svg>
);
export const SearchIcon = () => (
  <svg {...base}>
    <circle cx="11" cy="11" r="7" />
    <path d="M20 20l-3.5-3.5" />
  </svg>
);
export const LockIcon = (p: P) => (
  <svg {...base} className={p.className}>
    <rect x="5" y="11" width="14" height="10" rx="2" />
    <path d="M8 11V8a4 4 0 0 1 8 0v3" />
  </svg>
);
export const CloseIcon = () => (
  <svg {...base} width={16} height={16}>
    <path d="M6 6l12 12M18 6L6 18" />
  </svg>
);
export const InfoIcon = () => (
  <svg {...base} width={14} height={14} style={{ flex: "none", marginTop: 1 }}>
    <circle cx="12" cy="12" r="9" />
    <path d="M12 11v5M12 8h.01" />
  </svg>
);
export const WarnIcon = () => (
  <svg {...base} width={16} height={16} style={{ flex: "none", marginTop: 1 }}>
    <path d="M12 3l10 18H2z" />
    <path d="M12 10v5M12 18h.01" />
  </svg>
);
export const Chevron = ({ open }: { open: boolean }) => (
  <svg {...base} width={14} height={14} style={{ transform: open ? "rotate(90deg)" : undefined, transition: "transform .15s", flex: "none" }}>
    <path d="M9 6l6 6-6 6" />
  </svg>
);
export const LeafIcon = (p: P) => (
  <svg {...base} className={p.className}>
    <path d="M5 19c0-9 5-14 15-14 0 10-5 15-14 15" />
    <path d="M5 19l7-7" />
  </svg>
);
export const PauseIcon = (p: P) => (
  <svg {...base} className={p.className}>
    <path d="M9 6v12M15 6v12" />
  </svg>
);
export const LimitIcon = (p: P) => (
  <svg {...base} className={p.className}>
    <path d="M12 4v12M7 11l5 5 5-5M5 20h14" />
  </svg>
);

/** The executable's own icon, or a letter tile while it loads or when there is none. */
export function ProcIcon({ name, exe, size = 18 }: { name: string; exe?: string | null; size?: number }) {
  const src = useIcon(exe ?? null);
  if (src) return <img className="proc-img" src={src} width={size} height={size} alt="" draggable={false} />;
  let h = 0;
  for (const c of name.toLowerCase()) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return (
    <span
      className="proc-icon"
      style={{ background: `hsl(${h % 360} 40% 36%)`, width: size, height: size, fontSize: size * 0.55 }}
      aria-hidden="true"
    >
      {name.replace(/^[^a-z0-9]+/i, "").charAt(0).toUpperCase() || "?"}
    </span>
  );
}
