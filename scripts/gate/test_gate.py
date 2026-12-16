"""Unit tests of the gate's pure parts: python3 -m unittest discover -s scripts/gate -p 'test_*.py'."""

import json
import tempfile
import unittest
from pathlib import Path

import gate

STANDARD = json.loads((Path(gate.__file__).parent / "standard.json").read_text())


class CronTest(unittest.TestCase):
    def test_intervals(self):
        self.assertEqual(gate.cron_interval_seconds("0 7 * * * ?"), 3600)
        self.assertEqual(gate.cron_interval_seconds("0 0/3 * * * ?"), 180)
        # hours 2, 7, 12, 17, 22: the shortest gap is 22:40 to 02:40
        self.assertEqual(gate.cron_interval_seconds("0 40 2/5 * * ?"), 4 * 3600)

    def test_minutes_with_start(self):
        self.assertEqual(gate.cron_interval_seconds("0 1/10 * * * ?"), 600)
        self.assertEqual(gate.cron_interval_seconds("0 30 6 * * ?"), 86400)
        self.assertEqual(gate.cron_interval_seconds("0 0 6 ? * MON"), 7 * 86400)

    def test_field(self):
        self.assertEqual(gate.cron_field("2/5", 0, 23), {2, 7, 12, 17, 22})
        self.assertEqual(gate.cron_field("1-3,9", 0, 59), {1, 2, 3, 9})
        self.assertEqual(gate.cron_field("MON-FRI", 1, 7, gate.DOW_NAMES), {2, 3, 4, 5, 6})


class JobsTest(unittest.TestCase):
    def test_component_jobs(self):
        with tempfile.TemporaryDirectory() as tmp:
            Path(tmp, "data").mkdir()
            Path(tmp, "data", "Jobs.xml").write_text("""<entity-facade-xml type="seed">
  <moqui.service.job.ServiceJob jobName="a_job" serviceName="a.B.run#C" cronExpression="0 0/3 * * * ?" paused="N">
    <parameters parameterName="limit" parameterValue="5"/>
  </moqui.service.job.ServiceJob>
  <moqui.service.job.ServiceJobParameter jobName="a_job" parameterName="mode" parameterValue="x"/>
  <moqui.service.job.ServiceJob jobName="no_service"/>
</entity-facade-xml>""")
            jobs = gate.component_jobs(tmp)
            self.assertEqual(len(jobs), 1)
            self.assertEqual(jobs[0]["serviceName"], "a.B.run#C")
            self.assertEqual(jobs[0]["parameters"], {"limit": "5", "mode": "x"})


class JudgeTest(unittest.TestCase):
    def row(self, rule_id, value, limit=None):
        rule = next(r for r in STANDARD["rows"] if r["id"] == rule_id)
        return {"id": "x", "rule": rule, "value": value, "limit": limit if limit is not None else rule.get("limit")}

    def test_limit(self):
        self.assertTrue(gate.judge(self.row("lcp", 2400), {}, STANDARD)["pass"])
        self.assertFalse(gate.judge(self.row("lcp", 2600), {}, STANDARD)["pass"])
        self.assertFalse(gate.judge(self.row("lcp", None), {}, STANDARD)["pass"])
        self.assertTrue(gate.judge(self.row("asks.ledger", True, True), {}, STANDARD)["pass"])
        self.assertFalse(gate.judge(self.row("asks.ledger", False, True), {}, STANDARD)["pass"])

    def test_error_fails(self):
        row = self.row("lcp", 100)
        row["error"] = "timeout"
        self.assertFalse(gate.judge(row, {}, STANDARD)["pass"])

    def test_ratchet_and_noise(self):
        # noise = max(2 x spread, 5% of value): 100 + max(2 x 10, 5) = 120
        ratchet = {"x": {"value": 100, "spread": 10}}
        self.assertTrue(gate.judge(self.row("service.p95", 120), ratchet, STANDARD)["pass"])
        self.assertFalse(gate.judge(self.row("service.p95", 121), ratchet, STANDARD)["pass"])
        # a small spread: the 5% floor, 100 + 5
        ratchet = {"x": {"value": 100, "spread": 1}}
        self.assertEqual(gate.judge(self.row("service.p95", 105), ratchet, STANDARD)["ratchet"], 105)
        self.assertFalse(gate.judge(self.row("service.p95", 106), ratchet, STANDARD)["pass"])
        # the absolute ceiling holds whatever the ratchet
        ratchet = {"x": {"value": 900, "spread": 0}}
        self.assertFalse(gate.judge(self.row("service.p95", 600), ratchet, STANDARD)["pass"])

    def test_heap_noise_is_ten_percent(self):
        ratchet = {"x": {"value": 20, "spread": 0}}
        self.assertTrue(gate.judge(self.row("heap.peak", 22), ratchet, STANDARD)["pass"])
        self.assertFalse(gate.judge(self.row("heap.peak", 22.1), ratchet, STANDARD)["pass"])

    def test_no_ratchet_row(self):
        row = gate.judge(self.row("service.p95", 10), {}, STANDARD)
        self.assertTrue(row["pass"])
        self.assertTrue(row["ratchetMissing"])


class StatsTest(unittest.TestCase):
    def test_percentile(self):
        values = list(range(1, 21))
        self.assertEqual(gate.percentile(values, 95), 19)
        self.assertEqual(gate.percentile(values, 50), 10)
        self.assertIsNone(gate.percentile([], 95))

    def test_median_spread(self):
        self.assertEqual(gate.median_spread([3, 1, 2]), (2, 2))
        self.assertEqual(gate.median_spread([None]), (None, None))


class LogTest(unittest.TestCase):
    LINES = [
        "2026-11-18 22:08:34.360 ERROR [moqui-job-1] a.Svc - Story 123 failed: 'abc'",
        "2026-11-18 22:08:35.001 ERROR [moqui-job-2] a.Svc - Story 456 failed: 'xyz'",
        "2026-11-18 22:08:35.002 INFO  [main] a.Svc - fine",
        "2026-11-18 22:08:35.003 ERROR [main] script - JavaScript heap out of memory at 64 MiB",
    ]

    def test_fingerprints(self):
        fps = gate.error_fingerprints(self.LINES)
        self.assertEqual(len(fps), 2)
        self.assertEqual(fps["a.Svc - Story <n> failed: '<s>'"]["count"], 2)

    def test_oom(self):
        self.assertEqual(len(gate.oom_lines(self.LINES)), 1)


class AsksTest(unittest.TestCase):
    def test_rows(self):
        with tempfile.TemporaryDirectory() as tmp:
            Path(tmp, "home.md").write_text("| Id | Quote | Source | Ask | Check | Status |\n"
                                            "| A-1 | \"make it fast\" | chat 2026-11-02 | fast | lcp | open |\n")
            Path(tmp, "bad.md").write_text("| A-1 | no quote | | x | y | z |\n")
            rows = {r["id"]: r for r in gate.asks_rows(tmp, ["home", "bad", "none"])}
            self.assertTrue(rows["asks.home"]["value"])
            self.assertFalse(rows["asks.bad"]["value"])
            self.assertFalse(rows["asks.none"]["value"])


if __name__ == "__main__":
    unittest.main()
