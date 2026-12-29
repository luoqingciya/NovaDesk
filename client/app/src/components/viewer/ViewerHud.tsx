import { Monitor } from "lucide-react";
import { memo } from "react";
import type { Messages } from "../../i18n";
import { useViewerSample, type ViewerStatsStore } from "../useViewerStats";

export const ViewerElapsedTime = memo(function ViewerElapsedTime({
  store,
  label,
}: {
  store: ViewerStatsStore;
  label: string;
}) {
  const sample = useViewerSample(store);
  return <time aria-label={label}>{sample.time}</time>;
});

export const ViewerDisplayIndicator = memo(function ViewerDisplayIndicator({
  store,
  switchable,
  displayLabel,
  t,
  onCycle,
}: {
  store: ViewerStatsStore;
  switchable: boolean;
  displayLabel: string;
  t: Messages;
  onCycle: () => void;
}) {
  const sample = useViewerSample(store);
  const resolution = sample.width ? `${sample.width} × ${sample.height}` : "";
  if (switchable) {
    return (
      <button
        type="button"
        className="viewer-display is-switchable"
        aria-label={`${displayLabel} · ${t.switchDisplay}`}
        title={`${t.clickSwitchDisplay}${resolution ? ` · ${resolution}` : ""}`}
        onClick={onCycle}
      >
        <Monitor size={16} aria-hidden="true" />
        <span>{displayLabel}</span>
      </button>
    );
  }
  return (
    <div className="viewer-display" title={resolution || t.primaryDisplay}>
      <Monitor size={16} aria-hidden="true" />
      <span>{t.primaryDisplay}</span>
    </div>
  );
});

export const ViewerHud = memo(function ViewerHud({
  store,
  panelOpen,
  path,
  rtt,
  t,
}: {
  store: ViewerStatsStore;
  panelOpen: boolean;
  path: string;
  rtt: number | null;
  t: Messages;
}) {
  const sample = useViewerSample(store);
  const resolution = sample.width ? `${sample.width} × ${sample.height}` : "";
  return (
    <div className={panelOpen ? "viewer-hud shifted" : "viewer-hud"} aria-label={t.performance}>
      <span>{sample.time}</span>
      <span>{path}</span>
      {sample.width > 0 && (
        <>
          <span>
            {sample.codec} · {sample.fps}
            {sample.target ? ` / ${sample.target}` : ""} FPS
          </span>
          {sample.tier > 0 && (
            <span>
              {t.adaptive} −{sample.tier}
            </span>
          )}
          <span>{sample.kbps} Kbps</span>
          {sample.hasTiming && (
            <div className={sample.stale ? "viewer-hud-timing is-stale" : "viewer-hud-timing"}>
              {sample.target > 0 && (
                <span>
                  {t.capture} {sample.capture} · {t.encode} {sample.encode} ms
                </span>
              )}
              {sample.delivery !== null && (
                <span>
                  {t.delivery} ≈ {sample.delivery} ms
                </span>
              )}
              <span>
                {t.frameTime} {sample.decode} · {t.render} {sample.render} ms
              </span>
              {sample.total !== null && (
                <span>
                  {t.total} ≈ {sample.total} ms
                </span>
              )}
            </div>
          )}
        </>
      )}
      {rtt !== null && <span>{t.metricRtt(rtt)}</span>}
      {resolution && <span>{resolution}</span>}
      {(sample.tier >= 2 || (rtt !== null && rtt > 220)) && (
        <span className="viewer-hud-warn">{t.highJitterWarning}</span>
      )}
    </div>
  );
});
