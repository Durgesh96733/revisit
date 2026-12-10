import { useEffect, useMemo, useRef, useState } from "react";
import { t } from "../i18n";

export interface Command {
  id: string;
  label: string;
  hint?: string;
  run: () => void;
}

/** Ctrl+K command palette. Commands are already filtered by role. */
export function CommandPalette({ commands, onClose }: { commands: Command[]; onClose: () => void }) {
  const [q, setQ] = useState("");
  const [active, setActive] = useState(0);
  const input = useRef<HTMLInputElement>(null);

  const list = useMemo(() => {
    const s = q.trim().toLowerCase();
    return s ? commands.filter((c) => c.label.toLowerCase().includes(s) || c.hint?.toLowerCase().includes(s)) : commands;
  }, [q, commands]);

  useEffect(() => input.current?.focus(), []);
  useEffect(() => setActive(0), [q]);

  const run = (c: Command | undefined) => {
    if (!c) return;
    onClose();
    c.run();
  };

  return (
    <div className="fixed inset-0 z-20 flex items-start justify-center bg-black/40 pt-24" role="dialog" aria-modal="true" aria-label={t("palette.title")} onClick={onClose}>
      <div className="card w-[32rem] !p-2" onClick={(e) => e.stopPropagation()}>
        <input
          ref={input}
          className="input"
          placeholder={t("palette.placeholder")}
          value={q}
          maxLength={80}
          onChange={(e) => setQ(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape") onClose();
            else if (e.key === "ArrowDown") { e.preventDefault(); setActive((a) => Math.min(a + 1, list.length - 1)); }
            else if (e.key === "ArrowUp") { e.preventDefault(); setActive((a) => Math.max(a - 1, 0)); }
            else if (e.key === "Enter") run(list[active]);
          }}
          aria-activedescendant={list[active] ? `cmd-${list[active]!.id}` : undefined}
        />
        <ul className="mt-2 max-h-80 overflow-auto" role="listbox">
          {list.length === 0 && <li className="p-3 text-slate-500">{t("palette.none")}</li>}
          {list.map((c, i) => (
            <li
              key={c.id}
              id={`cmd-${c.id}`}
              role="option"
              aria-selected={i === active}
              className={`flex cursor-pointer justify-between rounded-lg p-3 ${i === active ? "bg-accent text-white" : ""}`}
              onMouseEnter={() => setActive(i)}
              onClick={() => run(c)}
            >
              <span>{c.label}</span>
              {c.hint && <span className="text-sm opacity-70">{c.hint}</span>}
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}
