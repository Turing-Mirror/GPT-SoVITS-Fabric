"""Release credentials come only from the process environment; no service calls."""
import os
import unittest
from types import SimpleNamespace
from unittest.mock import patch

import publish_asset


class PublishCredentialsTests(unittest.TestCase):
    def test_missing_environment_token_does_not_run_cli(self):
        with patch.dict(os.environ, {}, clear=True), patch.object(publish_asset.subprocess, "run") as run:
            with self.assertRaisesRegex(SystemExit, "CNB_TOKEN"):
                publish_asset.cnb("releases", "get-release-by-tag")
            run.assert_not_called()

    def test_environment_token_is_inherited_without_command_line_copy(self):
        with patch.dict(os.environ, {"CNB_TOKEN": "test-only-secret"}, clear=True), \
             patch.object(publish_asset.shutil, "which", return_value="cnb"), \
             patch.object(publish_asset.subprocess, "run", return_value=SimpleNamespace(returncode=0, stdout="ok", stderr="")) as run:
            self.assertEqual(publish_asset.cnb("releases", "get-release-by-tag"), "ok")
            self.assertEqual(run.call_args.args[0], ["cnb", "releases", "get-release-by-tag"])
            self.assertNotIn("test-only-secret", str(run.call_args))


if __name__ == "__main__":
    unittest.main()
