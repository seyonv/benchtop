#!/usr/bin/env python3
"""Tests for tbvf. Run with: python3 -m unittest test_tbvf -v"""

import contextlib
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parent))

import tbvf


class TestEnvId(unittest.TestCase):
    def test_parses_owner_name_and_version(self):
        e = tbvf.parse_env_id("primeintellect/general-agent@0.1.0")
        self.assertEqual((e.owner, e.name, e.version),
                         ("primeintellect", "general-agent", "0.1.0"))
        self.assertEqual(e.slug, "primeintellect/general-agent")
        self.assertEqual(e.dirname("0.1.0"), "primeintellect__general-agent@0.1.0")

    def test_unpinned_has_no_version(self):
        self.assertIsNone(tbvf.parse_env_id("zapier/AutomationBench").version)

    def test_rejects_ids_that_could_escape_the_cache(self):
        for bad in ("general-agent", "a/b/c", "../x/y", "a/..", "a/b@../z", ""):
            with self.assertRaises(ValueError, msg=bad):
                tbvf.parse_env_id(bad)


class TestCache(unittest.TestCase):
    def test_cache_root_honours_override(self):
        with mock.patch.dict(os.environ, {"BENCHTOP_VF_CACHE": "/tmp/x"}):
            self.assertEqual(tbvf.cache_root(), Path("/tmp/x"))

    def test_cache_root_default(self):
        env = {k: v for k, v in os.environ.items() if k != "BENCHTOP_VF_CACHE"}
        with mock.patch.dict(os.environ, env, clear=True):
            self.assertEqual(tbvf.cache_root(),
                             Path.home() / ".cache" / "benchtop" / "vf")

    def test_find_env_dir_picks_newest_version_when_unpinned(self):
        with tempfile.TemporaryDirectory() as tmp, \
                mock.patch.dict(os.environ, {"BENCHTOP_VF_CACHE": tmp}):
            env = tbvf.parse_env_id("a/b")
            old = tbvf.env_dir(env, "0.1.0")
            new = tbvf.env_dir(env, "0.2.0")
            old.mkdir(parents=True)
            new.mkdir(parents=True)
            os.utime(old, (1000, 1000))
            os.utime(new, (2000, 2000))
            self.assertTrue(tbvf.find_env_dir(env).name.endswith("@0.2.0"))

    def test_find_env_dir_pinned(self):
        with tempfile.TemporaryDirectory() as tmp, \
                mock.patch.dict(os.environ, {"BENCHTOP_VF_CACHE": tmp}):
            tbvf.env_dir(tbvf.parse_env_id("a/b"), "0.1.0").mkdir(parents=True)
            self.assertIsNotNone(tbvf.find_env_dir(tbvf.parse_env_id("a/b@0.1.0")))
            self.assertIsNone(tbvf.find_env_dir(tbvf.parse_env_id("a/b@0.9.0")))
            self.assertIsNone(tbvf.find_env_dir(tbvf.parse_env_id("a/c")))

    def test_tool_check_names_the_install_command(self):
        with mock.patch("shutil.which", return_value=None):
            self.assertIn("uv tool install prime", tbvf.tool_check(("prime",)))

    def test_tool_check_none_when_present(self):
        with mock.patch("shutil.which", return_value="/bin/x"):
            self.assertIsNone(tbvf.tool_check())


class TestMain(unittest.TestCase):
    def test_subcommands_are_stubs_returning_2(self):
        for sub in ("hub", "pull", "anatomy", "install", "tasks"):
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                code = tbvf.main([sub, "a/b"] if sub != "hub" else [sub])
            self.assertEqual(code, 2, sub)
            self.assertIn("not implemented", out.getvalue())


if __name__ == "__main__":
    unittest.main()
