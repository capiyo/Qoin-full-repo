import unittest
from datetime import date

from research.binance_data import archive_periods, parse_date


class BinanceDataTests(unittest.TestCase):
    def test_full_month_uses_monthly_archive(self):
        self.assertEqual(archive_periods(date(2026, 10, 1), date(2026, 10, 31)),
                         [("monthly", "2026-10")])

    def test_partial_month_uses_daily_archives(self):
        self.assertEqual(archive_periods(date(2026, 10, 30), date(2026, 11, 2)), [
            ("daily", "2026-10-30"), ("daily", "2026-10-31"),
            ("daily", "2026-11-01"), ("daily", "2026-11-02"),
        ])

    def test_full_month_then_partial_month(self):
        self.assertEqual(archive_periods(date(2026, 10, 1), date(2026, 11, 2)), [
            ("monthly", "2026-10"), ("daily", "2026-11-01"), ("daily", "2026-11-02"),
        ])

    def test_rejects_reversed_date_range(self):
        with self.assertRaises(ValueError):
            archive_periods(date(2026, 11, 2), date(2026, 11, 1))

    def test_parse_date_requires_iso_format(self):
        self.assertEqual(parse_date("2026-11-30"), date(2026, 11, 30))
        with self.assertRaises(Exception):
            parse_date("30/11/2026")


if __name__ == "__main__":
    unittest.main()
