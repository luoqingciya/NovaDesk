import os
from pathlib import Path
import runpy
import unittest

monitor = runpy.run_path(str(Path(__file__).resolve().parents[1] / "e2e" / "monitor-relay.py"))


class RelayMemoryTest(unittest.TestCase):
    def test_empty_or_short_runs_do_not_report_a_trend(self):
        summary = monitor["summarize"]([])
        self.assertIsNone(summary["signal"]["sampled_peak"])
        rows = [dict(seconds=10 * i, client=i, relay=i, signal=i) for i in range(1, 11)]
        self.assertEqual(monitor["summarize"](rows)["client"], {"sampled_peak": 10})

    def test_excludes_warmup_and_uses_first_and_last_thirty_samples(self):
        rows = [dict(seconds=10 * i, client=i, relay=7, signal=200-i) for i in range(1, 181)]
        rows[0]["relay"] = 500
        rows[100]["relay"] = 98
        summary = monitor["summarize"](rows)
        self.assertEqual(summary["client"]["first_median"], 20.5)
        self.assertEqual(summary["client"]["last_median"], 165.5)
        self.assertEqual(summary["relay"]["sampled_peak"], 500)
        self.assertEqual(summary["relay"]["delta"], 0)
        self.assertEqual(summary["signal"]["delta"], -145)

    @unittest.skipUnless(Path("/proc/self/status").exists(), "Linux RSS")
    def test_current_process_rss_is_positive(self):
        self.assertGreater(monitor["rss_kib"](os.getpid()), 0)
