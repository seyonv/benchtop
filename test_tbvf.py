#!/usr/bin/env python3
"""Tests for tbvf. Run with: python3 -m unittest test_tbvf -v"""

import contextlib
import io
import json
import os
import sys
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parent))

import tbvf

FIXTURE_HUB = Path(__file__).parent / "testdata" / "vf" / "hub-page.json"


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


class TestHub(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        patcher = mock.patch.dict(os.environ, {"BENCHTOP_VF_CACHE": self.tmp.name})
        patcher.start()
        self.addCleanup(patcher.stop)
        self.text = FIXTURE_HUB.read_text()

    def ok_run(self, stdout=None):
        return mock.Mock(return_value=subprocess.CompletedProcess(
            [], 0, stdout=self.text if stdout is None else stdout, stderr=""))

    def test_argv_for_default_and_filtered_listing(self):
        self.assertEqual(tbvf.hub_argv(None, None, "stars", 1),
            ["prime","--plain","env","list","--output","json","-n","50","-p","1","--sort","stars","--order","desc"])
        self.assertEqual(tbvf.hub_argv("math", "v1", "name", 2)[-8:],
            ["--sort","name","--order","asc","-s","math","-t","v1"])

    def test_rows_carry_generation_from_the_v1_tag(self):
        rows = tbvf.hub_rows(json.loads(FIXTURE_HUB.read_text()))["environments"]
        self.assertEqual({r["generation"] for r in rows}, {"v1", "legacy"})
        self.assertTrue(all(r["id"].count("/") == 1 for r in rows))

    def test_pulled_and_installed_follow_the_cache_dirs(self):
        d = tbvf.cache_root() / "envs" / "hud__hud-text-2048@0.1.0"
        (d / "src").mkdir(parents=True)
        (d / "venv").mkdir()
        rows = {r["id"]: r for r in tbvf.hub_rows(json.loads(self.text))["environments"]}
        self.assertTrue(rows["hud/hud-text-2048"]["pulled"])
        self.assertTrue(rows["hud/hud-text-2048"]["installed"])
        self.assertFalse(rows["zapier/AutomationBench"]["pulled"])
        self.assertFalse(rows["zapier/AutomationBench"]["installed"])

    def test_fresh_cache_is_served_without_calling_prime(self):
        run = self.ok_run()
        first, err = tbvf.hub(None, None, "stars", 1, run=run, now=lambda: 1000.0)
        self.assertIsNone(err)
        self.assertIsNone(first["cached_age_s"])
        second, err = tbvf.hub(None, None, "stars", 1, run=run, now=lambda: 1500.0)
        self.assertIsNone(err)
        self.assertEqual(run.call_count, 1)
        self.assertEqual(second["cached_age_s"], 500)
        self.assertEqual(second["environments"], first["environments"])

    def test_stale_cache_is_returned_with_its_age_when_prime_fails(self):
        tbvf.hub(None, None, "stars", 1, run=self.ok_run(), now=lambda: 1000.0)
        bad = mock.Mock(return_value=subprocess.CompletedProcess([], 1, stdout="", stderr="boom"))
        payload, err = tbvf.hub(None, None, "stars", 1, run=bad, now=lambda: 1000.0 + 4000)
        self.assertIsNotNone(err)
        self.assertGreaterEqual(payload["cached_age_s"], 3600)
        self.assertTrue(payload["environments"])

    def test_no_cache_and_no_prime_gives_empty_listing_and_an_error(self):
        run = mock.Mock(side_effect=subprocess.TimeoutExpired("prime", 30))
        payload, err = tbvf.hub(None, None, "stars", 1, run=run)
        self.assertIsNotNone(err)
        self.assertEqual(payload["environments"], [])
        self.assertIsNone(payload["cached_age_s"])

    def test_garbage_stdout_is_an_error_not_a_crash(self):
        payload, err = tbvf.hub(None, None, "stars", 1, run=self.ok_run("<html>"))
        self.assertIsNotNone(err)
        self.assertEqual(payload["environments"], [])

    def test_rows_with_missing_tags_or_description_do_not_crash(self):
        rows = tbvf.hub_rows({"environments": [{"environment": "a/b"}]})["environments"]
        self.assertEqual(rows[0]["tags"], [])
        self.assertEqual(rows[0]["description"], "")
        self.assertEqual(rows[0]["generation"], "legacy")

    def test_row_with_unparseable_id_is_kept_unpulled(self):
        rows = tbvf.hub_rows({"environments": [{"environment": "weird id"}]})["environments"]
        self.assertEqual(len(rows), 1)
        self.assertFalse(rows[0]["pulled"])
        self.assertFalse(rows[0]["installed"])

    def test_cli_json_output_includes_error_key(self):
        payload = tbvf.hub_rows(json.loads(self.text))
        out = io.StringIO()
        with mock.patch("tbvf.tool_check", return_value=None), \
                mock.patch("tbvf.hub", return_value=({**payload, "cached_age_s": None}, None)), \
                contextlib.redirect_stdout(out), \
                contextlib.redirect_stderr(io.StringIO()):
            code = tbvf.main(["hub", "--json"])
        self.assertEqual(code, 0)
        data = json.loads(out.getvalue())
        self.assertIn("error", data)
        self.assertIsNone(data["error"])
        self.assertTrue(data["environments"])


class TestMain(unittest.TestCase):
    def test_subcommands_are_stubs_returning_2(self):
        for sub in ("pull", "anatomy", "install", "tasks"):
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                code = tbvf.main([sub, "a/b"])
            self.assertEqual(code, 2, sub)
            self.assertIn("not implemented", out.getvalue())


if __name__ == "__main__":
    unittest.main()
