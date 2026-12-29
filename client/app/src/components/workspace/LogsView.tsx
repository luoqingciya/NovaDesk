import { memo, useMemo, useState } from "react";
import { classifyLogEntry, formatLogEntry, type Locale, type Messages } from "../../i18n";

interface LogsViewProps {
  activityLog: string[];
  locale: Locale;
  t: Messages;
}

export const LogsView = memo(function LogsView({
  activityLog,
  locale,
  t,
}: LogsViewProps) {
  const [logQuery, setLogQuery] = useState("");
  const [issuesOnly, setIssuesOnly] = useState(false);

  const logs = useMemo(() => {
    const q = logQuery.trim().toLowerCase();
    return activityLog
      .map((entry) => ({
        level: classifyLogEntry(entry),
        text: formatLogEntry(entry, locale),
      }))
      .filter(
        (item) =>
          (!issuesOnly || item.level === "warn" || item.level === "error") &&
          (!q || item.text.toLowerCase().includes(q)),
      );
  }, [activityLog, locale, issuesOnly, logQuery]);

  return (
    <section className="card" aria-labelledby="logs-heading">
      <h2 id="logs-heading">{t.logsHeading}</h2>
      <div className="log-filters">
        <input
          type="search"
          value={logQuery}
          onChange={(e) => setLogQuery(e.target.value)}
          placeholder={t.logSearch}
          aria-label={t.logSearch}
        />
        <button
          aria-pressed={issuesOnly}
          className={issuesOnly ? "primary" : undefined}
          onClick={() => setIssuesOnly((v) => !v)}
        >
          {t.errorsOnly}
        </button>
      </div>
      {logs.length === 0 ? (
        <p className="uu-device-sub">
          {activityLog.length ? t.nothingFound : t.emptyLogsText}
        </p>
      ) : (
        <ul className="log-list tabular" aria-label={t.activityLogAria}>
          {logs.map((entry, idx) => (
            <li key={`${idx}-${entry.text}`} data-level={entry.level}>
              {entry.text}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
});
