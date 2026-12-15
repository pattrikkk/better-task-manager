import { useEffect, useState } from "react";
import { errorText } from "../backend";
import { useApp } from "../actions";
import { bytes, dateTime, duration, pct, rate } from "../format";
import type { ProcessDetails, ProcessRow } from "../types";
import { CloseIcon, InfoIcon, ProcIcon } from "./Icons";

interface Props {
  selection: { pid: number; startTime: number };
  row: ProcessRow | null;
  onClose: () => void;
}

const DETAILS_REFRESH_MS = 3000;

export function ProcessPanel({ selection, row, onClose }: Props) {
  const ctx = useApp();
  const [details, setDetails] = useState<ProcessDetails | null>(null);
  const [error, setError] = useState<string | null>(null);
  const exited = row === null;

  useEffect(() => {
    if (exited) return;
    let alive = true;
    const load = () =>
      ctx.api
        .getProcessDetails(selection.pid)
        .then((d) => alive && d.startTime === selection.startTime && (setDetails(d), setError(null)))
        .catch((e) => alive && setError(errorText(e)));
    load();
    const t = setInterval(load, DETAILS_REFRESH_MS);
    return () => {
      alive = false;
      clearInterval(t);
    };
  }, [ctx.api, selection.pid, selection.startTime, exited]);

  const name = row?.name ?? details?.name ?? `PID ${selection.pid}`;
  const isProtected = row?.protected ?? details?.protected ?? false;

  return (
    <aside className="detail" aria-label={`Details for ${name}`}>
      <div className="detail-head">
        <ProcIcon name={name} exe={row?.exe ?? details?.exe} size={36} />
        <div style={{ minWidth: 0 }}>
          <h2>{row?.windowTitle ?? name}</h2>
          <div className="muted num">{name} · PID {selection.pid}</div>
        </div>
        <button className="close" onClick={onClose} aria-label="Close details">
          <CloseIcon />
        </button>
      </div>

      <div className="detail-body">
        {exited ? (
          <div className="note"><InfoIcon />This process has exited.</div>
        ) : (
          <div className="metric-row">
            <div className="metric"><div className="label">CPU</div><div className="value">{pct(row.cpu, 1)}</div></div>
            <div className="metric"><div className="label">Memory</div><div className="value">{bytes(row.memory)}</div></div>
            <div className="metric"><div className="label">Disk</div><div className="value">{rate(row.diskPerSec)}</div></div>
            <div className="metric">
              <div className="label">GPU</div>
              <div className="value">{row.gpu === null ? "—" : pct(row.gpu, 1)}</div>
            </div>
          </div>
        )}

        {error && !exited && <div className="note"><InfoIcon />{error}</div>}

        {details && (
          <>
            <section>
              <h3 className="section-title">General</h3>
              <dl className="props">
                <dt>Started</dt><dd>{dateTime(details.startTime)}</dd>
                <dt>Running for</dt><dd className="num">{duration(details.runTime)}</dd>
                <dt>Parent</dt>
                <dd>{details.parentPid !== null ? `${details.parentName ?? "Unknown"} (${details.parentPid})` : "None"}</dd>
                <dt>Children</dt><dd className="num">{details.children}</dd>
                <dt>User</dt><dd>{row?.user ?? details.user ?? "Unavailable"}</dd>
                <dt>Session</dt><dd className="num">{row?.session ?? "—"}</dd>
              </dl>
            </section>
            <section>
              <h3 className="section-title">Resources</h3>
              <dl className="props">
                <dt>Virtual memory</dt><dd className="num">{bytes(details.virtualMemory)}</dd>
                <dt>Total read</dt><dd className="num">{bytes(details.diskReadTotal)}</dd>
                <dt>Total written</dt><dd className="num">{bytes(details.diskWriteTotal)}</dd>
              </dl>
            </section>
            <section>
              <h3 className="section-title">Location</h3>
              <dl className="props">
                <dt>Image</dt><dd>{details.exe ?? "Access denied"}</dd>
                <dt>Working dir</dt><dd>{details.cwd ?? "Access denied"}</dd>
              </dl>
            </section>
            {details.commandLine.length > 0 && (
              <section>
                <h3 className="section-title">Command line</h3>
                <div className="cmdline">{details.commandLine.join(" ")}</div>
              </section>
            )}
          </>
        )}
      </div>

      <div className="detail-foot">
        {isProtected && (
          <div className="note">
            <InfoIcon />
            {details?.protectedReason ?? "Task Manager protects this process."}
          </div>
        )}
        <div className="row-actions">
          <button
            className="btn"
            disabled={exited}
            onClick={(e) => {
              const r = e.currentTarget.getBoundingClientRect();
              if (row) ctx.showProcessMenu([row], r.left, r.top - 8, row.windowTitle ?? row.name);
            }}
          >
            More actions
          </button>
          <button
            className="btn btn-danger"
            disabled={exited || isProtected}
            onClick={() =>
              row &&
              ctx.confirm({
                title: `End ${row.windowTitle ?? row.name}?`,
                body: `Process ${row.pid} will stop immediately. Unsaved work in it will be lost.`,
                confirmLabel: "End task",
                danger: true,
                run: async () => {
                  try {
                    await ctx.api.endProcess(row.pid, row.startTime);
                    ctx.toast(`Ended ${row.name}`);
                  } catch (e) {
                    ctx.toast(errorText(e), true);
                  }
                },
              })
            }
          >
            End task
          </button>
        </div>
      </div>
    </aside>
  );
}
