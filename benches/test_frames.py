"""Check the frame benchmarks without opening a terminal."""

import csv
import subprocess
import unittest

from observe import TEXT, build


class FrameCosts(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.binary = build()

    def test_excludes_initial_draw(self):
        header = subprocess.check_output([self.binary, "--header"], text=True).strip()

        def capture(scene):
            run = subprocess.run(
                [self.binary, "--terminal", "HalfBlocks", "6", "13", scene],
                input=b"!",
                capture_output=True,
                check=True,
            )
            (row,) = csv.DictReader([header, run.stderr.decode()])
            self.assertEqual(int(row["frames"]), 300)
            self.assertGreaterEqual(float(row["producer_cpu_us"]), 0)
            return run.stdout, row

        # Both scenes start with the same checkerboard. Static writes it only once.
        initial, static = capture("Static")
        self.assertTrue(initial)
        self.assertEqual(int(static["bytes"]), 0)
        self.assertEqual(float(static["bytes_per_frame"]), 0)

        output, scroll = capture("Scroll")
        self.assertTrue(output.startswith(initial))
        written = len(output) - len(initial)
        self.assertGreater(written, 0)
        self.assertEqual(int(scroll["bytes"]), written)
        self.assertEqual(scroll["bytes_per_frame"], f"{written / 300:.2f}")
        self.assertGreater(float(scroll["producer_cpu_us"]), 0)

    def test_stalled_writer(self):
        run = subprocess.run(
            [self.binary, "--stalled"], capture_output=True, check=True, text=True
        )
        rows = list(csv.DictReader(run.stderr.splitlines()))
        backends = ["Kitty", "Sixel", *TEXT]
        self.assertEqual(len(rows), 2 * len(backends))
        for backend in backends:
            with self.subTest(backend=backend):
                cases = {r["policy"]: r for r in rows if r["backend"] == backend}
                drop = cases["DropNewest"]
                keep = cases["KeepLatest"]
                for row, sent, last in [(drop, 1, 1), (keep, 2, 300)]:
                    self.assertEqual(int(row["frames"]), 300)
                    self.assertEqual(int(row["transmitted"]), sent)
                    self.assertEqual(int(row["drops"]), 300 - sent)
                    self.assertEqual(int(row["last_frame"]), last)

                # Both policies finish the same short write before any new frame.
                first = int(drop["bytes"])
                latest = int(keep["bytes"]) - first
                self.assertGreater(first, 1)
                self.assertGreater(latest, 0)
                self.assertEqual(int(drop["peak_bytes"]), first)
                self.assertEqual(int(keep["peak_bytes"]), max(first, latest))


if __name__ == "__main__":
    unittest.main()
