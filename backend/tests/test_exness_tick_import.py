import io
import unittest
import zipfile

from research.import_exness_tick_history import parse_exness_tick_file


class ExnessTickImportTests(unittest.TestCase):
    def test_parses_csv_with_iso_timestamps_and_quotes(self):
        raw = (
            "Symbol,Timestamp,Bid,Ask\n"
            "EURUSD,2025-11-10T00:00:00.100Z,1.15434,1.15435\n"
            "EURUSD,2025-11-10T00:00:00.250Z,1.15432,1.15436\n"
        ).encode()
        digest, rows, invalid = parse_exness_tick_file(raw)
        self.assertEqual(len(digest), 64)
        self.assertEqual(invalid, 0)
        self.assertEqual(len(rows["EURUSD"]), 2)
        self.assertEqual(rows["EURUSD"][0]["ts_ms"], 1762732800100)
        self.assertEqual(rows["EURUSD"][0]["row_index"], 0)

    def test_parses_numeric_epoch_milliseconds_without_symbol_column(self):
        raw = b"Timestamp;Bid;Ask\n1762732800100;1.15434;1.15435\n"
        _digest, rows, invalid = parse_exness_tick_file(raw, symbol_override="EURUSDm")
        self.assertEqual(invalid, 0)
        self.assertEqual(rows["EURUSDM"][0]["ts_ms"], 1762732800100)

    def test_reads_csv_inside_zip_archive(self):
        buffer = io.BytesIO()
        with zipfile.ZipFile(buffer, "w") as archive:
            archive.writestr("ticks.csv", "Symbol,Timestamp,Bid,Ask\nXAUUSD,1762732800,2650.1,2650.2\n")
        _digest, rows, invalid = parse_exness_tick_file(buffer.getvalue())
        self.assertEqual(invalid, 0)
        self.assertEqual(len(rows["XAUUSD"]), 1)

    def test_rejects_non_finite_quotes(self):
        raw = (
            b"Symbol,Timestamp,Bid,Ask\n"
            b"EURUSD,1762732800,1.1,1.2\n"
            b"EURUSD,1762732801,nan,1.2\n"
            b"EURUSD,1762732802,1.1,inf\n"
        )
        _digest, rows, invalid = parse_exness_tick_file(raw)
        self.assertEqual(invalid, 2)
        self.assertEqual(len(rows["EURUSD"]), 1)

    def test_skips_invalid_quotes_and_rejects_empty_valid_dataset(self):
        raw = b"Symbol,Timestamp,Bid,Ask\nEURUSD,1762732800,1.2,1.1\n"
        with self.assertRaises(ValueError):
            parse_exness_tick_file(raw)


if __name__ == "__main__":
    unittest.main()
