import { useEffect, useState } from "react";
import { useApp } from "../actions";
import { bytes, pct, rate } from "../format";
import type { Snapshot, UserRow } from "../types";
import { UsersIcon } from "./Icons";

export function UsersView({ snapshot }: { snapshot: Snapshot }) {
  const { api } = useApp();
  const [users, setUsers] = useState<UserRow[]>([]);
  useEffect(() => {
    api.listUsers().then(setUsers).catch(() => {});
  }, [api, snapshot.timestamp]);
  return (
    <>
      <header className="page-header" data-tauri-drag-region>
        <h1>Users</h1>
        <span className="muted num">{users.length} signed in</span>
      </header>
      <div className="page-body">
        <div className="table-card pad">
          <table className="mini-table">
            <thead>
              <tr><th>User</th><th>Session</th><th>Status</th><th>Processes</th><th>CPU</th><th>Memory</th><th>Disk</th></tr>
            </thead>
            <tbody>
              {users.map((u) => (
                <tr key={u.session.id}>
                  <td><span className="name-cell"><span className="avatar"><UsersIcon /></span>{u.session.user}</span></td>
                  <td>{u.session.id} <span className="faint">({u.session.station})</span></td>
                  <td>{u.session.state}</td>
                  <td>{u.processes}</td>
                  <td>{pct(u.cpu, 1)}</td>
                  <td>{bytes(u.memory)}</td>
                  <td>{rate(u.diskPerSec)}</td>
                </tr>
              ))}
            </tbody>
          </table>
          {users.length === 0 && <div className="empty">Loading…</div>}
        </div>
      </div>
    </>
  );
}
