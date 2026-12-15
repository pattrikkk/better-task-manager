import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";

export interface MenuItem {
  label: string;
  icon?: ReactNode;
  onSelect?: () => void;
  disabled?: boolean;
  danger?: boolean;
  checked?: boolean;
  hint?: string;
  submenu?: MenuItem[];
  separator?: boolean;
}

interface Props {
  x: number;
  y: number;
  items: MenuItem[];
  onClose: () => void;
  label: string;
}

/** Keyboard-navigable context menu with one level of submenus. */
export function ContextMenu({ x, y, items, onClose, label }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ x, y });
  const [open, setOpen] = useState<number | null>(null);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const r = el.getBoundingClientRect();
    setPos({
      x: Math.min(x, window.innerWidth - r.width - 8),
      y: Math.min(y, window.innerHeight - r.height - 8),
    });
    el.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
  }, [x, y]);

  useEffect(() => {
    const close = (e: Event) => {
      if (ref.current && !ref.current.contains(e.target as Node)) onClose();
    };
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && (e.stopPropagation(), onClose());
    window.addEventListener("mousedown", close, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("blur", onClose);
    window.addEventListener("resize", onClose);
    return () => {
      window.removeEventListener("mousedown", close, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("blur", onClose);
      window.removeEventListener("resize", onClose);
    };
  }, [onClose]);

  return (
    <div
      ref={ref}
      className="menu"
      role="menu"
      aria-label={label}
      style={{ left: pos.x, top: pos.y }}
      onContextMenu={(e) => e.preventDefault()}
    >
      <MenuList items={items} open={open} setOpen={setOpen} onClose={onClose} />
    </div>
  );
}

function MenuList({ items, open, setOpen, onClose, sub }: {
  items: MenuItem[];
  open: number | null;
  setOpen: (i: number | null) => void;
  onClose: () => void;
  sub?: boolean;
}) {
  const move = (e: React.KeyboardEvent, dir: number) => {
    e.preventDefault();
    const list = [...(e.currentTarget.parentElement?.parentElement?.querySelectorAll<HTMLButtonElement>(":scope > div > button:not(:disabled)") ?? [])];
    const i = list.indexOf(e.currentTarget as HTMLButtonElement);
    list[(i + dir + list.length) % list.length]?.focus();
  };
  return (
    <>
      {items.map((it, i) =>
        it.separator ? (
          <div key={i} className="menu-sep" role="separator" />
        ) : (
          <div key={i} className="menu-row" onMouseEnter={() => setOpen(it.submenu ? i : null)}>
            <button
              role={it.checked !== undefined ? "menuitemcheckbox" : "menuitem"}
              aria-checked={it.checked}
              aria-haspopup={it.submenu ? "menu" : undefined}
              aria-expanded={it.submenu ? open === i : undefined}
              disabled={it.disabled}
              className={`menu-item${it.danger ? " danger" : ""}`}
              onClick={() => {
                if (it.submenu) return setOpen(open === i ? null : i);
                onClose();
                it.onSelect?.();
              }}
              onKeyDown={(e) => {
                if (e.key === "ArrowDown") move(e, 1);
                else if (e.key === "ArrowUp") move(e, -1);
                else if (e.key === "ArrowRight" && it.submenu) {
                  e.preventDefault();
                  setOpen(i);
                  setTimeout(() => (e.target as HTMLElement).parentElement?.querySelector<HTMLButtonElement>(".submenu button:not(:disabled)")?.focus());
                } else if (e.key === "ArrowLeft" && sub) {
                  e.preventDefault();
                  setOpen(null);
                  ((e.target as HTMLElement).closest(".menu-row")?.parentElement?.closest(".menu-row")?.querySelector("button") as HTMLButtonElement | null)?.focus();
                }
              }}
            >
              <span className="menu-check">{it.checked ? "✓" : it.icon ?? null}</span>
              <span className="menu-label">{it.label}</span>
              {it.hint && <span className="menu-hint">{it.hint}</span>}
              {it.submenu && <span className="menu-arrow">›</span>}
            </button>
            {it.submenu && open === i && (
              <div className="menu submenu" role="menu" aria-label={it.label}>
                <SubMenu items={it.submenu} onClose={onClose} />
              </div>
            )}
          </div>
        ),
      )}
    </>
  );
}

function SubMenu({ items, onClose }: { items: MenuItem[]; onClose: () => void }) {
  const [open, setOpen] = useState<number | null>(null);
  return <MenuList items={items} open={open} setOpen={setOpen} onClose={onClose} sub />;
}
