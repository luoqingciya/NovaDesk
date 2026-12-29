import { memo, useEffect, useState } from "react";
import { ChevronLeft, ChevronRight, ChevronUp, Copy, Eye, History, Keyboard, LayoutGrid, Monitor, MonitorSmartphone, Plus, Settings2, Star } from "lucide-react";
import { MESSAGES, type Locale } from "../i18n";
import type { ClientSnapshot, SessionScope } from "../types/session";
import { formatGroupedDeviceId } from "./DeviceLibrary";
import "../styles/mobile.css";

export const phoneLabels = {
  "zh-CN": {
    title: "可控设备", assist: "远程协助", mine: "我的", all: "全部设备", saved: "收藏设备",
    manage: "管理设备", online: "在线", connected: "在线设备", enter: "进入桌面", back: "返回",
    watch: "开始观看", start: "开始远控", partner: "远控伙伴设备", help: "输入对方的设备 ID 发起连接。如果对方设置了访问密码，请一并填写。",
    placeholder: "请输入设备 ID", actions: "操作", windows: "切换窗口",
    shortcuts: "快捷操作", view: "观看模式", empty: "还没有可控设备", hint: "添加常用设备，或通过远程协助连接伙伴。",
  },
  "en-US": {
    title: "Devices", assist: "Remote assistance", mine: "Me", all: "All devices", saved: "Favorites",
    manage: "Manage devices", online: "Online", connected: "Online devices", enter: "Enter desktop", back: "Back",
    watch: "Start viewing", start: "Start control", partner: "Control a partner’s device", help: "Enter the remote device ID and the access password if required.",
    placeholder: "Enter device ID", actions: "Actions", windows: "Switch window",
    shortcuts: "Quick actions", view: "View only", empty: "No devices yet", hint: "Save a device or connect through Remote assistance.",
  },
};

interface Props {
  snapshot: ClientSnapshot;
  locale: Locale;
  preview: string;
  busy: boolean;
  assist: (id: string, scope: SessionScope) => void;
  resume: (tool?: "panel" | "keyboard") => void;
  manage: () => void;
  historyList: () => void;
  copy: (id: string) => void;
  save: (id: string) => void;
}

export const MobileDevices = memo(function MobileDevices({ snapshot, locale, preview, busy, assist, resume, manage, historyList, copy, save }: Props) {
  const p = phoneLabels[locale];
  const t = MESSAGES[locale];
  const [selected, select] = useState("");
  const [filter, setFilter] = useState("all");
  const [collapsed, collapse] = useState<string[]>([]);
  const { saved_devices: saved, recent_devices: recent, session } = snapshot;
  const live = session.kind === "active" && session.role === "controller" ? session.peer_id : "";
  const alias = (id: string) => saved.find(d => d.id === id)?.alias || formatGroupedDeviceId(id);
  const favorite = (id: string) => saved.some(d => d.id === id);
  const groups: [string, string[]][] = [
    [p.connected, live ? [live] : []],
    [p.saved, filter === "recent" ? [] : saved.map(d => d.id).filter(id => id !== live)],
    [t.recent, filter === "saved" ? [] : recent.map(d => d.id).filter(id => id !== live && (filter === "recent" || !favorite(id)))],
  ];

  useEffect(() => {
    if (!selected) return;
    const back = () => { if (!history.state?.device) select(""); };
    window.addEventListener("popstate", back);
    return () => {
      window.removeEventListener("popstate", back);
      if (history.state?.device === selected) history.back();
    };
  }, [selected]);

  const picture = (id: string) => (
    <span className="device-picture">
      {live === id && preview ? <img src={preview} alt="" /> : <Monitor size={36} strokeWidth={1.5} />}
    </span>
  );
  const badge = <span className="device-online">{p.online}</span>;
  if (selected) {
    const active = selected === live;
    const enter = () => active ? resume() : assist(selected, "control");
    const blocked = !active && busy;
    return (
      <div className="phone-detail">
        <header>
          <button aria-label={p.back} onClick={() => history.back()}><ChevronLeft /></button>
          {active && badge}
          <h1>{alias(selected)}</h1>
          <button aria-label={p.manage} onClick={manage}><Settings2 size={20} /></button>
        </header>
        <section className="phone-tile">
          <button className="enter-desktop" disabled={blocked} onClick={enter}>
            {picture(selected)}
            <span>{p.enter}<ChevronRight size={18} /></span>
          </button>
          <div className="device-actions">
            <button onClick={() => copy(selected)}><Copy />{t.copyIdBtn}</button>
            {active ? <button onClick={() => resume("panel")}><Settings2 />{p.actions}</button> :
              <button disabled={blocked} onClick={() => assist(selected, "view_only")}><Eye />{p.view}</button>}
            <button onClick={() => favorite(selected) ? manage() : save(selected)}><Star />{favorite(selected) ? p.manage : p.saved}</button>
            <button onClick={() => history.back()}><LayoutGrid />{p.all}</button>
          </div>
        </section>
        <h2>{p.shortcuts}</h2>
        <div className="phone-tile detail-list">
          <button disabled={blocked} onClick={enter}><Monitor />{active ? t.resumeViewer : p.assist}<ChevronRight /></button>
          {active && session.kind === "active" && session.input_enabled && <button onClick={() => resume("keyboard")}><Keyboard />{t.keyboard}<ChevronRight /></button>}
          <button onClick={historyList}><History />{t.recent}<ChevronRight /></button>
        </div>
      </div>
    );
  }
  return (
    <div className="phone-devices">
      <header>
        <h1>{p.title}</h1>
        <label><MonitorSmartphone size={16} />
          <select aria-label={p.all} value={filter} onChange={e => setFilter(e.target.value)}>
            <option value="all">{p.all}</option><option value="saved">{p.saved}</option><option value="recent">{t.recent}</option>
          </select>
        </label>
      </header>
      {groups.map(([name, ids]) => ids.length > 0 && (
        <section key={name}>
          <button className="device-group" aria-expanded={!collapsed.includes(name)}
            onClick={() => collapse(collapsed.includes(name) ? collapsed.filter(n => n !== name) : [...collapsed, name])}>
            {name} {ids.length}<ChevronUp size={16} />
          </button>
          {!collapsed.includes(name) && ids.map(id => (
            <button className="phone-device" key={id} onClick={() => {
              history.pushState({ device: id }, "");
              select(id);
              document.scrollingElement?.scrollTo?.(0, 0);
            }}>
              {picture(id)}
              {id === live && badge}
              <span><strong>{alias(id)}</strong><small><Monitor size={15} />{id === live ? t.sessionActive : formatGroupedDeviceId(id)}</small></span>
              <ChevronRight size={19} />
            </button>
          ))}
        </section>
      ))}
      {!groups.some(([, ids]) => ids.length) && (
        <div className="devices-empty">
          <MonitorSmartphone size={44} strokeWidth={1.5} /><strong>{p.empty}</strong><span>{p.hint}</span>
          <button className="primary" disabled={busy} onClick={() => assist("", "control")}>{p.assist}</button>
        </div>
      )}
      <button className="phone-manage" onClick={manage}><Plus size={17} />{p.manage}</button>
    </div>
  );
});
