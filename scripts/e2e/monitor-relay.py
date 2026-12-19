"""Measure Linux resident memory for the three local relay test processes."""
import json
from pathlib import Path
from statistics import median
import subprocess
import sys
import time
import urllib.request


def rss_kib(pid):
    for line in Path(f"/proc/{pid}/status").read_text().splitlines():
        if line.startswith("VmRSS:"):
            return int(line.split()[1])
    raise ProcessLookupError(pid)


def summarize(samples):
    # Ignore the first minute. Compare non-overlapping windows of up to 5 min.
    steady = [row for row in samples if row["seconds"] >= 60]
    size = min(30, len(steady) // 2)
    result = {}
    for name in ("client", "signal", "relay"):
        stats = {"sampled_peak": max((row[name] for row in samples), default=None)}
        if size >= 3:
            early = median(row[name] for row in steady[:size])
            late = median(row[name] for row in steady[-size:])
            stats.update(first_median=early, last_median=late, delta=late - early)
        result[name] = stats
    return result


def check_cleanup():
    def info(port):
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/info", timeout=3) as resp:
            return json.load(resp)

    for _ in range(30):
        signal, relay = info(18106), info(18105)
        counts = dict(active_leases=signal["active_leases"], active_sessions=signal["active_sessions"],
                      active_relays=relay["active_relays"], waiting_peers=relay["waiting_peers"])
        if not any(counts.values()):
            return counts
        time.sleep(.1)
    raise SystemExit(f"Residual session state: {counts}")


def run(binary, seconds, relay_pid, signal_pid):
    cmd = [binary, "--signal-ws", "ws://127.0.0.1:18106/ws/v1", "--duration-secs", seconds]
    samples = []
    start = time.monotonic()
    deadline = start + int(seconds) + 45
    with subprocess.Popen(cmd, stdout=subprocess.PIPE) as client:
        try:
            while True:
                left = deadline - time.monotonic()
                if left <= 0:
                    raise TimeoutError("Relay soak exceeded deadline")
                try:
                    output, _ = client.communicate(timeout=min(10, left))
                    break
                except subprocess.TimeoutExpired:
                    try:
                        row = dict(seconds=round(time.monotonic() - start, 2),
                                   client=rss_kib(client.pid), signal=rss_kib(signal_pid),
                                   relay=rss_kib(relay_pid))
                    except (FileNotFoundError, ProcessLookupError):
                        if client.poll() is None:
                            raise
                        continue
                    samples.append(row)
                    print(json.dumps(row), file=sys.stderr, flush=True)
        finally:
            if client.poll() is None:
                client.kill()
        if client.returncode:
            raise SystemExit(f"Relay client exited with {client.returncode}")
    report = json.loads(output)
    if not (report["frames_sent"] == report["frames_received"] > 0
            and report["duration_secs"] >= int(seconds)
            and (int(seconds) < 12 or report["heartbeat_rounds"] > 0)):
        raise SystemExit(f"Invalid soak results: {report}")
    report.update(rss_samples_kib=samples, rss_summary_kib=summarize(samples), cleanup=check_cleanup())
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    run(*sys.argv[1:])
