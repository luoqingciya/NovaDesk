import { memo, useState, type FormEvent } from "react";
import { Clock3, Monitor, MonitorSmartphone, Pencil, Pin, PinOff, Plus, Star, Trash2, X } from "lucide-react";
import { isValidDeviceId, type ClientBridge } from "../api/clientBridge";
import type { ClientSnapshot, SavedDevice, SessionScope } from "../types/session";
import { MESSAGES, type Locale } from "../i18n";

export function formatGroupedDeviceId(id: string): string {
  return id.replace(/^(\d{3})(\d{3})(\d{3})$/, "$1 $2 $3");
}

interface Props {
  initialRecent?: boolean;
  snapshot: ClientSnapshot;
  locale: Locale;
  bridge: ClientBridge;
  currentId: string;
  idle: boolean;
  scope: SessionScope;
  select: (id: string) => void;
  connect: (id: string) => void;
  runAction: (fn: () => Promise<ClientSnapshot>) => Promise<void>;
}

function readPins(): string[] {
  try {
    const ids = JSON.parse(localStorage.getItem("novadesk.pins") ?? "[]");
    return Array.isArray(ids) ? ids.filter(id => typeof id === "string") : [];
  } catch {
    return [];
  }
}

export const DeviceLibrary = memo(function DeviceLibrary({ initialRecent = false, snapshot, locale, bridge, currentId, idle, scope, select, connect, runAction }: Props) {
  const t = MESSAGES[locale];
  const [recent, setRecent] = useState(initialRecent);
  const [query, setQuery] = useState("");
  const [pins, setPins] = useState(readPins);
  const [removing, setRemoving] = useState("");
  const [editing, setEditing] = useState<SavedDevice | null>(null);
  const [invalid, setInvalid] = useState(false);
  const [pending, setPending] = useState(false);
  const saved = snapshot.saved_devices;
  const history = snapshot.recent_devices;
  const devices = recent
    ? history.map(d => ({ ...d, alias: saved.find(s => s.id === d.id)?.alias ?? d.id }))
    : [...saved].sort((a, b) => Number(pins.includes(b.id)) - Number(pins.includes(a.id)));
  const filter = query.trim().toLowerCase();
  const matches = devices.filter(d =>
    d.alias.toLowerCase().includes(filter) || d.id.toLowerCase().includes(filter.replace(/\s/g, ""))
  );

  function updatePins(updater: (prev: string[]) => string[]) {
    setPins(prev => {
      const ids = updater(prev);
      try { localStorage.setItem("novadesk.pins", JSON.stringify(ids)); } catch { /* Session only */ }
      return ids;
    });
  }

  function switchList(next: boolean) {
    setRecent(next);
    setRemoving("");
    setEditing(null);
    setInvalid(false);
    setQuery("");
  }

  function edit(device?: SavedDevice) {
    setRemoving("");
    setInvalid(false);
    setEditing(device ?? { id: "", alias: "", last_connected_ms: null });
  }

  function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!editing || pending) return;
    const data = new FormData(event.currentTarget);
    const id = String(data.get("id")).replace(/\s/g, "");
    const alias = String(data.get("alias")).trim();
    if (!isValidDeviceId(id)) {
      setInvalid(true);
      document.getElementById("add-device-id")?.focus();
      return;
    }
    setPending(true);
    void runAction(async () => {
      const next = await bridge.saveDevice(id, alias || (editing.id ? id : saved.find(d => d.id === id)?.alias) || id);
      switchList(false);
      return next;
    }).finally(() => setPending(false));
  }

  return (
    <section className="saved" aria-label={t.savedDevicesHeading}>
      <div className="library-head">
        <div className="library-tabs">
          {[false, true].map(value => (
            <button key={String(value)} aria-pressed={recent === value} disabled={pending}
              onClick={() => switchList(value)}>
              {value ? t.recent : t.savedDevicesHeading}
              <small>{value ? history.length : saved.length}</small>
            </button>
          ))}
        </div>
        {!recent && (
          <button className="add-device" aria-expanded={!!editing} disabled={pending}
            onClick={() => editing ? setEditing(null) : edit()}>
            {editing ? <X /> : <Plus />}{editing ? t.cancel : t.addDeviceHeading}
          </button>
        )}
      </div>
      {editing && (
        <form className="uu-connect-bar" key={editing.id} aria-label={t.addDeviceHeading}
          onKeyDown={e => { if (e.key === "Escape" && !pending) setEditing(null); }} onSubmit={save}>
          <div className="uu-connect-field">
            <label htmlFor="add-device-id">{t.addDeviceIdLabel}</label>
            <input id="add-device-id" name="id" type="text" defaultValue={editing.id}
              autoFocus={!editing.id} readOnly={!!editing.id || pending} autoCapitalize="none"
              spellCheck={false} aria-invalid={invalid} aria-describedby={invalid ? "add-id-error" : undefined}
              onChange={() => setInvalid(false)} placeholder={t.addDeviceIdPlaceholder} />
            {invalid && <span role="alert" id="add-id-error">{t.invalidId}</span>}
          </div>
          <div className="uu-connect-field">
            <label htmlFor="add-device-alias">{t.addDeviceAliasLabel}</label>
            <input id="add-device-alias" name="alias" type="text" autoFocus={!!editing.id} readOnly={pending}
              defaultValue={editing.id === editing.alias ? "" : editing.alias} placeholder={t.addDeviceAliasPlaceholder} />
          </div>
          <button className="primary" disabled={pending}>{t.saveDeviceBtn}</button>
        </form>
      )}
      {devices.length > 0 && (
        <input type="search" aria-label={t.searchDevices} placeholder={t.searchDevices}
          value={query} onChange={e => { setQuery(e.target.value); setRemoving(""); }} />
      )}
      {!editing && !devices.length && (
        <div className="empty-list">
          <span aria-hidden="true">{recent ? <Clock3 /> : <MonitorSmartphone />}</span>
          <strong>{recent ? t.emptyRecent : t.emptySavedDevices}</strong>
          <div>{recent ? t.recentHint : t.savedHint}</div>
        </div>
      )}
      {!!devices.length && !matches.length && <p role="status">{t.nothingFound}</p>}
      {matches.map(d => {
        const pinned = pins.includes(d.id);
        const favorite = saved.some(s => s.id === d.id);
        const last = history.find(h => h.id === d.id)?.last_connected_ms;
        return (
          <div key={d.id} className={currentId === d.id ? "saved-row selected" : "saved-row"}>
            <button className="select-device" disabled={!idle} aria-label={t.selectDeviceBtn(d.id)}
              onClick={() => select(d.id)}>
              <Monitor />
              <span>{d.alias !== d.id && <strong>{d.alias}</strong>}
                {formatGroupedDeviceId(d.id)}
                {last && <small>{t.lastConnected} · {new Date(last).toLocaleString(locale, {
                  dateStyle: "short", timeStyle: "short",
                })}</small>}
              </span>
            </button>
            {removing === d.id ? (
              <>
                <button onClick={() => setRemoving("")}>{t.cancel}</button>
                <button className="danger" onClick={() => {
                  setRemoving("");
                  void runAction(async () => {
                    const next = await bridge.removeDevice(d.id, recent);
                    if (!recent) updatePins(prev => prev.filter(id => id !== d.id));
                    if (editing?.id === d.id) setEditing(null);
                    return next;
                  });
                }}>{t.confirmRemove}</button>
              </>
            ) : (
              <>
                {!recent && (
                  <>
                    <button className="icon-action" aria-label={pinned ? t.unpin : t.pin} title={pinned ? t.unpin : t.pin} aria-pressed={pinned}
                      onClick={() => updatePins(prev => pinned ? prev.filter(id => id !== d.id) : [...prev, d.id])}>
                      {pinned ? <PinOff aria-hidden="true" /> : <Pin aria-hidden="true" />}
                    </button>
                    <button disabled={pending} className="icon-action" aria-label={t.rename} title={t.rename} onClick={() => edit(d)}><Pencil aria-hidden="true" /></button>
                  </>
                )}
                {recent && !favorite && (
                  <button className="icon-action" aria-label={t.favorite} title={t.favorite} onClick={() => {
                    switchList(false);
                    edit(d);
                  }}><Star aria-hidden="true" /></button>
                )}
                <button disabled={!idle || !snapshot.online} onClick={() => connect(d.id)}>{scope === "control" ? t.quickConnectBtn : t.requestViewOnlyBtn}</button>
                <button className="icon-action" disabled={pending} aria-label={recent ? t.removeRecent : t.removeDeviceBtn} title={recent ? t.removeRecent : t.removeDeviceBtn}
                  onClick={() => setRemoving(d.id)}><Trash2 aria-hidden="true" /></button>
              </>
            )}
          </div>
        );
      })}
    </section>
  );
});
