"""Fail closed on partial output and ambiguous text. No Mole or Trash access needed."""
from pathlib import Path
from subprocess import CompletedProcess
import tempfile
import unittest

from mole_probe import checked_output, clean_rows, purge_rows


class PreviewTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home = Path(temp.name).resolve()
        self.target = self.home / "Projects/web demo/target"
        self.target.mkdir(parents=True)
        self.row = "✓ [DRY RUN] ~/Projects/web demo/target, 10KB\n"

    def test_incomplete_even_with_valid_rows(self):
        for status, footer in [(1, "Dry run complete - no changes made"),
                               (0, "Dry run incomplete - no changes made"), (0, "")]:
            with self.assertRaises(RuntimeError):
                checked_output(CompletedProcess([], status, (self.row + footer).encode()))

    def test_purge(self):
        summary = "| Items: 1 |"
        self.assertEqual(purge_rows(self.row + summary, self.home), ["Projects/web demo/target"])
        for text in [self.row, self.row * 2 + "| Items: 2 |", self.row + "| Items: 2 |",
                     self.row.replace("web demo", "..") + summary,
                     self.row.replace("~/", "/") + summary, self.row.replace("10KB", "?") + summary]:
            with self.assertRaises(RuntimeError):
                purge_rows(text, self.home)
        self.target.rename(self.home / "other")
        self.target.symlink_to(self.home / "other")
        with self.assertRaises(RuntimeError):
            purge_rows(self.row + summary, self.home)

    def test_clean(self):
        export = self.home / ".config/mole/clean-list.txt"
        export.parent.mkdir(parents=True)
        header = "# Mole Cleanup Preview\n=== Developer tools ===\n"
        row = f"{self.target}  # 3KB\n"
        export.write_text(header + "/unrelated  # 3KB\n" + row + "# Summary\n")
        self.assertEqual(clean_rows(self.home), [self.target])
        for body in [row * 2, "relative  # 1KB\n", row.replace("3KB", "x  # 3KB"),
                     f"{self.home}/../other  # 3KB\n", f"{self.home}  # 3KB\n"]:
            export.write_text(header + body + "# Summary\n")
            with self.assertRaises(RuntimeError):
                clean_rows(self.home)


if __name__ == "__main__":
    unittest.main()
