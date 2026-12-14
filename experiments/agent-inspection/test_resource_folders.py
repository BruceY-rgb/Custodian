import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from resource_folders import reveal


class RevealTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name).resolve() / "有 空格"
        self.folder.mkdir()
        self.file = self.folder / "a,b.txt"
        self.file.touch()

    @patch("resource_folders.sys.platform", "win32")
    def test_explorer(self):
        with patch("os.startfile", create=True) as start:
            reveal(self.folder, True)
            start.assert_called_once_with(str(self.folder), "explore")
        with patch.dict(os.environ, {"SystemRoot": r"C:\Windows"}), patch("subprocess.Popen") as start:
            reveal(self.file, False)
            app = os.path.join(os.environ["SystemRoot"], "explorer.exe")
            start.assert_called_once_with(f'"{app}" /select,"{self.file}"', executable=app)

    @patch("resource_folders.sys.platform", "darwin")
    @patch("subprocess.run")
    def test_missing_or_replaced_target(self, launch):
        self.file.unlink()
        with self.assertRaises(OSError):
            reveal(self.file, False)
        self.file.symlink_to(self.folder)
        with self.assertRaises(OSError):
            reveal(self.file, True)
        launch.assert_not_called()
