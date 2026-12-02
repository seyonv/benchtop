#!/usr/bin/env python3
"""Tests for tbvf. Run with: python3 -m unittest test_tbvf -v"""

import contextlib
import io
import json
import os
import shutil
import sys
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parent))

import tbvf

FIXTURE_HUB = Path(__file__).parent / "testdata" / "vf" / "hub-page.json"
V1ENV = Path(__file__).parent / "testdata" / "vf" / "v1env"
LEGACYENV = Path(__file__).parent / "testdata" / "vf" / "legacyenv"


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
            (old / "src").mkdir(parents=True)
            (new / "src").mkdir(parents=True)
            os.utime(old, (1000, 1000))
            os.utime(new, (2000, 2000))
            self.assertTrue(tbvf.find_env_dir(env).name.endswith("@0.2.0"))

    def test_find_env_dir_pinned(self):
        with tempfile.TemporaryDirectory() as tmp, \
                mock.patch.dict(os.environ, {"BENCHTOP_VF_CACHE": tmp}):
            (tbvf.env_dir(tbvf.parse_env_id("a/b"), "0.1.0") / "src").mkdir(parents=True)
            self.assertIsNotNone(tbvf.find_env_dir(tbvf.parse_env_id("a/b@0.1.0")))
            self.assertIsNone(tbvf.find_env_dir(tbvf.parse_env_id("a/b@0.9.0")))
            self.assertIsNone(tbvf.find_env_dir(tbvf.parse_env_id("a/c")))

    def test_find_env_dir_ignores_dirs_without_src(self):
        with tempfile.TemporaryDirectory() as tmp, \
                mock.patch.dict(os.environ, {"BENCHTOP_VF_CACHE": tmp}):
            env = tbvf.parse_env_id("a/b")
            good = tbvf.env_dir(env, "0.1.0")
            stray = tbvf.env_dir(env, "unknown")
            (good / "src").mkdir(parents=True)
            stray.mkdir(parents=True)
            os.utime(good, (1000, 1000))
            os.utime(stray, (2000, 2000))
            self.assertEqual(tbvf.find_env_dir(env), good)
            self.assertIsNone(tbvf.find_env_dir(tbvf.parse_env_id("a/b@unknown")))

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

    def test_rows_strip_terminal_control_sequences(self):
        hostile = "a\x1b]0;pwned\x07b\x1b[31mred\x1b]52;c;Zm9v\x07\x9b2J"
        rows = tbvf.hub_rows({"environments": [{
            "environment": hostile, "description": hostile, "version": hostile,
            "updated_at": hostile, "tags": [hostile, "v1"]}]})["environments"]
        row = rows[0]
        for value in (row["id"], row["description"], row["version"], row["updated"],
                      *row["tags"]):
            self.assertNotRegex(value, r"[\x00-\x08\x0b-\x1f\x7f-\x9f]")
        self.assertEqual(row["description"], "a0;pwnedbred52;c;Zm9v2J")

    def test_table_output_has_no_escape_sequences(self):
        payload = {"environments": [{"environment": "a/b", "version": "1",
                                     "description": "x\x1b]8;;http://evil\x1b\\y"}]}
        out = io.StringIO()
        with mock.patch("tbvf.tool_check", return_value=None), \
                mock.patch("tbvf.hub", return_value=(
                    {**tbvf.hub_rows(payload), "cached_age_s": None}, "bad\x1b[2J")), \
                contextlib.redirect_stdout(out):
            tbvf.main(["hub"])
        self.assertNotIn("\x1b", out.getvalue())
        self.assertIn("x8;;http://evily", out.getvalue())

    def test_hub_error_from_prime_is_cleaned(self):
        bad = mock.Mock(return_value=subprocess.CompletedProcess(
            [], 1, stdout="", stderr="\x1b]0;t\x07boom"))
        _, err = tbvf.hub(None, None, "stars", 1, run=bad)
        self.assertNotIn("\x1b", err)
        self.assertIn("boom", err)

    def test_cache_write_failure_still_returns_the_rows(self):
        with mock.patch.object(os, "replace", side_effect=OSError("disk full")):
            payload, err = tbvf.hub(None, None, "stars", 1, run=self.ok_run())
        self.assertIsNone(err)
        self.assertTrue(payload["environments"])
        hub_dir = Path(self.tmp.name) / "hub"
        self.assertEqual(list(hub_dir.iterdir()) if hub_dir.exists() else [], [])

    def test_cache_dir_that_cannot_be_made_still_returns_the_rows(self):
        (Path(self.tmp.name) / "hub").write_text("a file, not a dir")
        payload, err = tbvf.hub(None, None, "stars", 1, run=self.ok_run())
        self.assertIsNone(err)
        self.assertTrue(payload["environments"])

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


def fake_pull(source, calls=None):
    def run(argv, **kwargs):
        if calls is not None:
            calls.append(argv)
        shutil.copytree(source, argv[argv.index("-t") + 1], dirs_exist_ok=True)
        return subprocess.CompletedProcess(argv, 0, "", "")
    return run


class TestPull(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        patcher = mock.patch.dict(os.environ, {"BENCHTOP_VF_CACHE": self.tmp.name})
        patcher.start()
        self.addCleanup(patcher.stop)
        quiet = mock.patch.object(sys, "stderr", io.StringIO())
        quiet.start()
        self.addCleanup(quiet.stop)
        self.env = tbvf.parse_env_id("x/mini-env")

    def incoming(self):
        return list((Path(self.tmp.name) / "envs").glob(".incoming-*"))

    def test_pull_argv_without_and_with_version(self):
        target = Path("/t")
        self.assertEqual(tbvf.pull_argv(tbvf.parse_env_id("a/b"), target),
                         ["prime", "--plain", "env", "pull", "a/b", "-t", "/t"])
        self.assertEqual(tbvf.pull_argv(tbvf.parse_env_id("a/b@1.2"), target),
                         ["prime", "--plain", "env", "pull", "a/b", "-t", "/t",
                          "-v", "1.2"])

    def test_project_meta_on_fixtures(self):
        v1 = tbvf.project_meta(V1ENV)
        self.assertEqual((v1["name"], v1["version"], v1["tags"], v1["verifiers_req"]),
                         ("mini-env", "0.2.0", ["v1"], "verifiers>=0.3.1"))
        legacy = tbvf.project_meta(LEGACYENV)
        self.assertEqual((legacy["name"], legacy["version"], legacy["tags"],
                          legacy["verifiers_req"]),
                         ("legacy-env", "0.1.3", [], "verifiers>=0.1.2"))

    def test_project_table_reads_fixtures(self):
        v1 = tbvf._project_table((V1ENV / "pyproject.toml").read_text())
        self.assertEqual(v1["name"], "mini-env")
        self.assertEqual(v1["version"], "0.2.0")
        self.assertEqual(v1["tags"], ["v1"])
        self.assertEqual(v1["dependencies"], ["verifiers>=0.3.1"])
        legacy = tbvf._project_table((LEGACYENV / "pyproject.toml").read_text())
        self.assertEqual(legacy["version"], "0.1.3")
        self.assertEqual(legacy["dependencies"], ["verifiers>=0.1.2"])
        self.assertNotIn("tags", legacy)

    def test_project_table_multiline_array_and_next_table(self):
        text = (
            '[project]\nname = \'odd\'  # trailing\nversion = "1.0"\n'
            'dependencies = [\n  # a comment\n  "verifiers[x]>=0.3",\n'
            '  "other",\n]\n\n'
            '[build-system]\nrequires = ["hatchling"]\n')
        table = tbvf._project_table(text)
        self.assertEqual(table["name"], "odd")
        self.assertEqual(table["dependencies"], ["verifiers[x]>=0.3", "other"])
        self.assertNotIn("requires", table)

    def test_project_meta_without_tomllib(self):
        with mock.patch.dict(sys.modules, {"tomllib": None}):
            meta = tbvf.project_meta(V1ENV)
        self.assertEqual(meta["version"], "0.2.0")
        self.assertEqual(meta["verifiers_req"], "verifiers>=0.3.1")

    def test_project_meta_missing_or_malformed(self):
        empty = Path(self.tmp.name) / "empty"
        empty.mkdir()
        meta = tbvf.project_meta(empty)
        self.assertEqual((meta["version"], meta["tags"], meta["verifiers_req"]),
                         ("unknown", [], None))
        (empty / "pyproject.toml").write_text("[project\nname = ")
        meta = tbvf.project_meta(empty)
        self.assertEqual((meta["version"], meta["verifiers_req"]), ("unknown", None))

    def test_project_meta_skips_other_dependencies_and_case(self):
        src = Path(self.tmp.name) / "p"
        src.mkdir()
        (src / "pyproject.toml").write_text(
            '[project]\nversion = "1"\n'
            'dependencies = ["verifiers-extra>=9.0", "Verifiers[x]>=0.3.2"]\n')
        self.assertEqual(tbvf.project_meta(src)["verifiers_req"], "Verifiers[x]>=0.3.2")

    def test_generation_rules(self):
        def gen(req, tags=()):
            return tbvf.generation({"verifiers_req": req, "tags": list(tags)})
        self.assertEqual(gen("verifiers>=0.3.1"), "v1")
        self.assertEqual(gen("verifiers[harbor]>=0.3.1"), "v1")
        self.assertEqual(gen("verifiers>=0.1.2"), "legacy")
        self.assertEqual(gen("verifiers==0.1.9"), "legacy")
        self.assertEqual(gen("verifiers>=0.1.2", ["v1"]), "legacy")
        self.assertEqual(gen("verifiers", ["v1"]), "v1")
        self.assertEqual(gen("verifiers"), "legacy")
        self.assertEqual(gen(None), "legacy")

    def test_pull_lands_in_versioned_dir_and_is_idempotent(self):
        calls = []
        path, error = tbvf.pull(self.env, run=fake_pull(V1ENV, calls))
        self.assertIsNone(error)
        self.assertEqual(path, Path(self.tmp.name) / "envs" / "x__mini-env@0.2.0")
        self.assertTrue((path / "src" / "pyproject.toml").is_file())
        self.assertEqual(calls[0][:6], ["prime", "--plain", "env", "pull", "x/mini-env", "-t"])
        again, error = tbvf.pull(self.env, run=fake_pull(V1ENV))
        self.assertEqual((again, error), (path, None))
        self.assertEqual(self.incoming(), [])

    def test_requested_version_names_the_dir_even_when_pyproject_disagrees(self):
        env = tbvf.parse_env_id("x/mini-env@0.3.0")
        calls = []
        path, error = tbvf.pull(env, run=fake_pull(V1ENV, calls))
        self.assertIsNone(error)
        self.assertEqual(path, tbvf.env_dir(env, "0.3.0"))
        self.assertEqual(calls[0][-2:], ["-v", "0.3.0"])
        self.assertIn("pyproject.toml says 0.2.0", sys.stderr.getvalue())
        self.assertEqual(tbvf.find_env_dir(env), path)
        self.assertIsNone(tbvf.find_env_dir(tbvf.parse_env_id("x/mini-env@0.2.0")))

    def test_anatomy_of_a_versioned_id_pulls_that_version_once(self):
        real = tbvf.pull
        calls = []
        out = io.StringIO()
        with mock.patch.object(tbvf, "tool_check", return_value=None), \
                mock.patch.object(tbvf, "pull", side_effect=lambda e: real(
                    e, run=fake_pull(V1ENV, calls))), \
                contextlib.redirect_stdout(out):
            self.assertEqual(tbvf.main(["anatomy", "x/mini-env@0.3.0", "--json"]), 0)
            self.assertEqual(json.loads(out.getvalue())["version"], "0.3.0")
            self.assertEqual(tbvf.main(["anatomy", "x/mini-env@0.3.0", "--json"]), 0)
        self.assertEqual(len(calls), 1)
        self.assertEqual(calls[0][-2:], ["-v", "0.3.0"])

    def test_pull_storage_error_is_an_error_not_a_traceback(self):
        with mock.patch.object(Path, "rename", side_effect=OSError("read-only")):
            path, error = tbvf.pull(self.env, run=fake_pull(V1ENV))
        self.assertIsNone(path)
        self.assertIn("read-only", error)
        self.assertEqual(self.incoming(), [])
        self.assertIsNone(tbvf.find_env_dir(self.env))

    def test_pull_failure_reports_last_stderr_line(self):
        def run(argv, **kwargs):
            Path(argv[argv.index("-t") + 1]).mkdir(parents=True, exist_ok=True)
            return subprocess.CompletedProcess(argv, 1, "", "warn\nnot found\n")
        self.assertEqual(tbvf.pull(self.env, run=run), (None, "not found"))
        self.assertEqual(self.incoming(), [])

    def test_hostile_version_becomes_unknown(self):
        src = Path(self.tmp.name) / "evil"
        src.mkdir()
        (src / "pyproject.toml").write_text('[project]\nversion = "../../x"\n')
        path, error = tbvf.pull(self.env, run=fake_pull(src))
        self.assertIsNone(error)
        self.assertEqual(path, tbvf.env_dir(self.env, "unknown"))

    def test_pull_prints_command_line_to_stderr(self):
        tbvf.pull(self.env, run=fake_pull(V1ENV))
        self.assertTrue(sys.stderr.getvalue().startswith("$ prime --plain env pull x/mini-env -t "))

    def test_pull_command_prints_summary(self):
        path, _ = tbvf.pull(self.env, run=fake_pull(V1ENV))
        out = io.StringIO()
        with mock.patch.object(tbvf, "tool_check", return_value=None), \
                mock.patch.object(tbvf, "pull", return_value=(path, None)), \
                contextlib.redirect_stdout(out):
            code = tbvf.main(["pull", "x/mini-env"])
        self.assertEqual(code, 0)
        self.assertIn("pulled x/mini-env@0.2.0 -> " + str(path), out.getvalue())
        self.assertIn("generation: v1 (verifiers>=0.3.1)", out.getvalue())

    def test_pull_command_reports_error(self):
        err = io.StringIO()
        with mock.patch.object(tbvf, "tool_check", return_value=None), \
                mock.patch.object(tbvf, "pull", return_value=(None, "boom")), \
                contextlib.redirect_stderr(err):
            self.assertEqual(tbvf.main(["pull", "x/mini-env"]), 1)
        self.assertIn("boom", err.getvalue())

    def test_pull_command_rejects_bad_id(self):
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            self.assertEqual(tbvf.main(["pull", "nope"]), 1)
        self.assertIn("not an environment id", err.getvalue())


class TestAnatomy(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.src = self.tmp / "src"
        shutil.copytree(V1ENV, self.src)

    @staticmethod
    def triples(result):
        return [(r["kind"], r["name"], r["detail"]) for r in result["rows"]]

    def test_v1_rows_in_order_with_real_lines(self):
        result = tbvf.anatomy(self.src)
        self.assertEqual(self.triples(result), [
            ("taskset", "MiniTaskset", ""), ("task", "MiniTask", ""),
            ("data", "MiniData", ""), ("config", "MiniConfig", ""),
            ("reward", "correct", "weight 0.75"), ("reward", "polite", "weight 1.0"),
            ("metric", "length", ""), ("tools", "toolsets()", ""),
            ("load", "load()", "")])
        self.assertEqual(result["generation"], "v1")
        self.assertEqual(result["id_hint"], tbvf.project_meta(self.src)["name"])
        self.assertEqual(result["version"], tbvf.project_meta(self.src)["version"])
        self.assertEqual(result["skipped"], [])
        for row in result["rows"]:
            self.assertEqual(row["file"], "mini_env/taskset.py")
            lines = (self.src / row["file"]).read_text().splitlines()
            line = lines[row["line"] - 1]
            if row["kind"] in ("reward", "metric"):
                self.assertIn("@vf." + row["kind"], line)
                self.assertIn(row["name"], lines[row["line"]])
            else:
                self.assertIn(row["name"].rstrip("()"), line)

    def test_legacy_rows(self):
        result = tbvf.anatomy(LEGACYENV)
        self.assertEqual(set(self.triples(result)), {
            ("entry", "load_environment()", ""), ("env", "SingleTurnEnv", ""),
            ("reward", "exact", "weight 1.0"), ("reward", "brevity", "weight 0.2")})
        self.assertEqual(result["generation"], "legacy")
        reward = next(r for r in result["rows"] if r["name"] == "exact")
        self.assertEqual(reward["line"], 3)

    def test_broken_file_is_skipped_not_fatal(self):
        (self.src / "broken.py").write_text("def (\n")
        result = tbvf.anatomy(self.src)
        self.assertEqual(result["skipped"], ["broken.py"])
        self.assertEqual(len(result["rows"]), 9)

    def test_invalid_utf8_is_skipped(self):
        (self.src / "bad.py").write_bytes(b"x = '\xff\xfe'\n")
        result = tbvf.anatomy(self.src)
        self.assertEqual(result["skipped"], ["bad.py"])
        self.assertEqual(len(result["rows"]), 9)

    def test_empty_directory(self):
        empty = self.tmp / "empty"
        empty.mkdir()
        result = tbvf.anatomy(empty)
        self.assertEqual(result["rows"], [])
        self.assertEqual(result["generation"], "legacy")

    def test_hidden_directories_not_scanned(self):
        venv = self.src / ".venv" / "lib"
        venv.mkdir(parents=True)
        (venv / "x.py").write_text("class Evil(Taskset): pass\n")
        result = tbvf.anatomy(self.src)
        self.assertEqual(len(result["rows"]), 9)
        self.assertNotIn("Evil", [r["name"] for r in result["rows"]])

    def test_symlinks_are_neither_scanned_nor_listed(self):
        outside = self.tmp / "outside"
        outside.mkdir()
        (outside / "secret.py").write_text("class Leak(Taskset): pass\n")
        (self.src / "link.py").symlink_to(outside / "secret.py")
        (self.src / "linkdir").symlink_to(outside, target_is_directory=True)
        (self.src / "badlink.py").symlink_to(outside / "missing.py")
        result = tbvf.anatomy(self.src)
        self.assertEqual(len(result["rows"]), 9)
        self.assertEqual(result["skipped"], [])
        self.assertNotIn("Leak", json.dumps(result))

    def test_exports_and_reward_weight_forms(self):
        (self.src / "extra.py").write_text(
            "__all__ = ['A', 'B']\n"
            "class T(vf.Task):\n"
            "    @vf.reward(weight=w)\n"
            "    def r1(self): pass\n"
            "    @vf.stop\n"
            "    def s(self): pass\n"
            "    def validate(self): pass\n")
        result = tbvf.anatomy(self.src)
        self.assertEqual(sorted(result["exports"]), ["A", "B", "MiniTaskset"])
        triples = self.triples(result)
        self.assertIn(("reward", "r1", "weight ?"), triples)
        self.assertIn(("stop", "s", ""), triples)
        self.assertIn(("validate", "validate()", ""), triples)

    def test_huge_int_weight_is_unknown_not_fatal(self):
        digits = "9" * 400
        (self.src / "huge.py").write_text(
            "class T(vf.Task):\n"
            f"    @vf.reward(weight={digits})\n"
            "    def r(self): pass\n"
            "def a(): pass\n"
            f"x = vf.Rubric(funcs=[a], weights=[{digits}])\n")
        result = tbvf.anatomy(self.src)
        triples = self.triples(result)
        self.assertIn(("reward", "r", "weight ?"), triples)
        self.assertIn(("reward", "a", "weight 1.0"), triples)
        self.assertEqual(len(result["rows"]), 9 + 3)

    def test_deep_subscript_chain_cannot_crash_scan(self):
        (self.src / "deep.py").write_text(
            "class A(x" + "[0]" * 50000 + "): pass\n")
        result = tbvf.anatomy(self.src)
        self.assertEqual(len([r for r in result["rows"] if r["file"] != "deep.py"]), 9)

    def test_deeply_nested_expression_cannot_crash_scan(self):
        (self.src / "nest.py").write_text("x = " + "(" * 50000 + "1" + ")" * 50000 + "\n")
        (self.src / "calls.py").write_text("x = f" + "()" * 50000 + "\n")
        result = tbvf.anatomy(self.src)
        self.assertEqual(len([r for r in result["rows"]
                              if r["file"] not in ("nest.py", "calls.py")]), 9)

    def test_first_priority_kind_wins_with_several_bases(self):
        (self.src / "multi.py").write_text("class M(vf.Task, vf.Taskset): pass\n")
        result = tbvf.anatomy(self.src)
        self.assertIn(("taskset", "M", ""), self.triples(result))
        self.assertNotIn(("task", "M", ""), self.triples(result))

    def test_write_anatomy_saves_json(self):
        env = self.tmp / "env"
        env.mkdir()
        shutil.copytree(V1ENV, env / "src")
        result = tbvf.write_anatomy(env)
        self.assertEqual(json.loads((env / "anatomy.json").read_text()), result)

    def test_handler_uses_cached_env_and_prints_json(self):
        cache = self.tmp / "cache"
        target = cache / "envs" / "o__mini@0.2.0"
        target.mkdir(parents=True)
        shutil.copytree(V1ENV, target / "src")
        out = io.StringIO()
        with mock.patch.dict(os.environ, {"BENCHTOP_VF_CACHE": str(cache)}), \
                mock.patch.object(tbvf, "pull", side_effect=AssertionError("no pull")), \
                contextlib.redirect_stdout(out):
            code = tbvf.main(["anatomy", "o/mini", "--json"])
        self.assertEqual(code, 0)
        self.assertEqual(len(json.loads(out.getvalue())["rows"]), 9)
        self.assertTrue((target / "anatomy.json").exists())

    def test_text_output_strips_escape_sequences(self):
        result = {"id_hint": "e\x1b]0;t\x07", "version": "1", "generation": "v1",
                  "verifiers_req": "verifiers\x1b[2J", "skipped": ["\x1bz.py"],
                  "rows": [{"kind": "reward", "name": "r\x1b]52;c;x\x07", "detail": "",
                            "file": "f\x9b.py", "line": 1}]}
        text = tbvf.format_anatomy(result)
        self.assertNotRegex(text, r"[\x00-\x08\x0b-\x1f\x7f-\x9f]")
        self.assertIn("r52;c;x", text)

    def test_handler_text_output(self):
        cache = self.tmp / "cache"
        target = cache / "envs" / "o__mini@0.2.0"
        target.mkdir(parents=True)
        shutil.copytree(V1ENV, target / "src")
        out = io.StringIO()
        with mock.patch.dict(os.environ, {"BENCHTOP_VF_CACHE": str(cache)}), \
                contextlib.redirect_stdout(out):
            code = tbvf.main(["anatomy", "o/mini"])
        self.assertEqual(code, 0)
        self.assertRegex(out.getvalue(), r"reward\s+correct \(weight 0\.75\)\s+mini_env/taskset\.py:\d+")


def _proc(code=0, out="", err=""):
    return subprocess.CompletedProcess([], code, out, err)


class TestConsentAndTasks(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.dir = self.tmp / "o__mini@0.2.0"
        shutil.copytree(V1ENV, self.dir / "src")
        self.slug = "o/mini"

    def consent(self):
        tbvf.give_consent(self.dir)

    def ensure(self, yes=False, answer=None, tty=True):
        ask = mock.Mock(side_effect=answer) if isinstance(answer, BaseException) \
            else mock.Mock(return_value=answer)
        out = io.StringIO()
        with mock.patch.object(sys.stdin, "isatty", return_value=tty):
            ok = tbvf.ensure_consent(self.dir, self.slug, yes, ask=ask, out=out)
        return ok, ask, out.getvalue()

    def test_already_consented(self):
        self.consent()
        ok, ask, _ = self.ensure()
        self.assertTrue(ok)
        ask.assert_not_called()

    def test_yes_flag_writes_file(self):
        ok, ask, _ = self.ensure(yes=True)
        self.assertTrue(ok)
        self.assertTrue(tbvf.has_consent(self.dir))
        ask.assert_not_called()

    def test_answers(self):
        for answer, expected in (("y", True), ("YES", True), ("N", False), ("", False)):
            if self.dir.joinpath("consented").exists():
                self.dir.joinpath("consented").unlink()
            ok, ask, out = self.ensure(answer=answer)
            self.assertEqual(ok, expected, answer)
            self.assertEqual(tbvf.has_consent(self.dir), expected, answer)
            ask.assert_called_once_with("Install? [y/N] ")
            self.assertIn("tbrun vf anatomy o/mini", out)

    def test_eof_and_non_tty_decline(self):
        ok, _, _ = self.ensure(answer=EOFError())
        self.assertFalse(ok)
        ok, ask, _ = self.ensure(answer="y", tty=False)
        self.assertFalse(ok)
        ask.assert_not_called()
        self.assertFalse(tbvf.has_consent(self.dir))

    def test_install_argv(self):
        d = Path("/e")
        self.assertEqual(tbvf.install_argv(d), [
            ["uv", "venv", "--python", "3.12", "/e/venv"],
            ["uv", "pip", "install", "--python", "/e/venv/bin/python", "-e", "/e/src"]])

    def test_install_failure_removes_venv(self):
        self.consent()
        calls = []

        def run(argv, **kw):
            calls.append(argv)
            if len(calls) == 1:
                (self.dir / "venv").mkdir()
                return _proc()
            return _proc(1, "", "building\nerror: no matching distribution\n")
        self.assertEqual(tbvf.install(self.dir, run=run), "error: no matching distribution")
        self.assertFalse((self.dir / "venv").exists())

    def test_install_twice_runs_once(self):
        self.consent()
        calls = []

        def run(argv, **kw):
            calls.append(argv)
            if len(calls) == 1:
                (self.dir / "venv" / "bin").mkdir(parents=True)
                (self.dir / "venv" / "bin" / "python").write_text("")
            return _proc()
        self.assertIsNone(tbvf.install(self.dir, run=run))
        self.assertEqual(len(calls), 2)
        self.assertIsNone(tbvf.install(self.dir, run=run))
        self.assertEqual(len(calls), 2)

    def test_install_waits_for_the_lock_then_skips_a_finished_install(self):
        import fcntl
        import threading
        self.consent()
        run = mock.Mock(return_value=_proc())
        result = []
        with open(self.dir / ".install.lock", "a") as held:
            fcntl.flock(held, fcntl.LOCK_EX)
            worker = threading.Thread(
                target=lambda: result.append(tbvf.install(self.dir, run=run)))
            with contextlib.redirect_stderr(io.StringIO()):
                worker.start()
                worker.join(0.3)
                self.assertTrue(worker.is_alive(), "install did not wait for the lock")
                (self.dir / "venv" / "bin").mkdir(parents=True)
                (self.dir / "venv" / "bin" / "python").write_text("")
                (self.dir / "venv" / ".installed").write_text("")
                fcntl.flock(held, fcntl.LOCK_UN)
                worker.join(5)
        self.assertEqual(result, [None])
        run.assert_not_called()
        self.assertTrue((self.dir / "venv" / ".installed").exists())

    def test_failed_install_leaves_no_installed_marker(self):
        self.consent()

        def run(argv, **kw):
            (self.dir / "venv" / "bin").mkdir(parents=True, exist_ok=True)
            (self.dir / "venv" / "bin" / "python").write_text("")
            return _proc(1 if argv[1] == "pip" else 0, "", "boom\n")
        self.assertEqual(tbvf.install(self.dir, run=run), "boom")
        self.assertFalse((self.dir / "venv" / ".installed").exists())

    def test_cli_consent_names_the_exact_version(self):
        env = tbvf.parse_env_id("o/mini")
        err = io.StringIO()
        stdin = io.StringIO("n\n")
        stdin.isatty = lambda: True
        with mock.patch.object(sys, "stdin", stdin), \
                contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()):
            self.assertFalse(tbvf._consent(self.dir, env, False))
        self.assertIn("install o/mini@0.2.0", err.getvalue())
        self.assertIn("tbrun vf anatomy o/mini@0.2.0", err.getvalue())

    def test_tasks_text_output_strips_escape_sequences(self):
        row = {"idx": 0, "key": "k", "name": None, "summary": "s\x1b]0;t\x07",
               "prompt": "p\x1b[2J\tq\nr", "system_prompt": None, "data": {}}
        text = tbvf.format_tasks({"tasks": [row], "truncated": False})
        self.assertNotRegex(text, r"[\x00-\x08\x0b-\x1f\x7f-\x9f]")
        self.assertIn("p\tq\n    r", text)

    def test_install_without_consent_never_runs(self):
        run = mock.Mock()
        self.assertIn("consent", tbvf.install(self.dir, run=run))
        run.assert_not_called()

    def test_tasks_argv(self):
        self.assertEqual(tbvf.tasks_argv(Path("/e"), "mini-env", 5), [
            "/e/venv/bin/python", "-I", str(tbvf.PROBE), "tasks",
            "--limit", "5", "--", "mini-env"])

    def rows(self, **extra):
        row = {"idx": 0, "key": "k0", "name": None, "prompt": "What  is\n0+0?",
               "system_prompt": None, "data": {"answer": "0"}}
        named = dict(row, idx=1, key="k1", name="sum-1")
        named["data"] = dict(extra) or {"answer": "1"}
        return json.dumps({"tasks": [row, named], "truncated": False})

    def test_tasks_success_and_cache(self):
        self.consent()
        run = mock.Mock(return_value=_proc(0, self.rows()))
        result = tbvf.tasks(self.dir, 10, run=run)
        self.assertIsNone(result["error"])
        self.assertEqual(result["env"], "o/mini@0.2.0")
        self.assertEqual([t["summary"] for t in result["tasks"]], ["What is 0+0?", "sum-1"])
        self.assertEqual(run.call_args[0][0], tbvf.tasks_argv(self.dir, "mini-env", 10))
        self.assertEqual(run.call_args[1]["timeout"], 120)
        self.assertTrue((self.dir / "tasks.json").exists())
        again = tbvf.tasks(self.dir, 10, run=run)
        self.assertEqual(again["tasks"], result["tasks"])
        self.assertEqual(run.call_count, 1)
        tbvf.tasks(self.dir, 10, refresh=True, run=run)
        self.assertEqual(run.call_count, 2)

    def test_summary_cut_to_120(self):
        self.consent()
        out = json.dumps({"tasks": [{"idx": 0, "key": "k", "name": None,
                                     "prompt": "x" * 300, "system_prompt": None,
                                     "data": {}}], "truncated": True})
        result = tbvf.tasks(self.dir, 1, run=mock.Mock(return_value=_proc(0, out)))
        self.assertEqual(result["tasks"][0]["summary"], "x" * 120)
        self.assertTrue(result["truncated"])

    def test_long_data_strings_cut(self):
        self.consent()
        out = self.rows(big="y" * 5000, small="ok", prompt="dup", idx=3)
        result = tbvf.tasks(self.dir, 10, run=mock.Mock(return_value=_proc(0, out)))
        data = result["tasks"][1]["data"]
        self.assertEqual(data["big"], "y" * 4000 + "… (+1000 chars)")
        self.assertEqual(data["small"], "ok")
        self.assertNotIn("prompt", data)
        self.assertNotIn("idx", data)

    def test_probe_failure_has_last_stderr_line_and_no_cache(self):
        self.consent()
        run = mock.Mock(return_value=_proc(1, "", "Traceback\n  x\nKeyError: 'HF_TOKEN'\n\n"))
        result = tbvf.tasks(self.dir, 10, run=run)
        self.assertEqual(result["error"], "KeyError: 'HF_TOKEN'")
        self.assertEqual(result["tasks"], [])
        self.assertFalse((self.dir / "tasks.json").exists())

    def test_timeout(self):
        self.consent()
        run = mock.Mock(side_effect=subprocess.TimeoutExpired("x", 120))
        result = tbvf.tasks(self.dir, 10, run=run)
        self.assertEqual(result["error"], "timed out after 120s")
        self.assertFalse((self.dir / "tasks.json").exists())

    def assert_rejected(self, stdout, code=0):
        run = mock.Mock(return_value=_proc(code, stdout, "noise\n"))
        result = tbvf.tasks(self.dir, 10, run=run)
        self.assertTrue(result["error"])
        self.assertEqual(result["tasks"], [])
        self.assertFalse((self.dir / "tasks.json").exists())
        return result

    def good_row(self, **over):
        row = {"idx": 0, "key": "k", "name": "n", "prompt": "p", "system_prompt": None,
               "data": {}}
        row.update(over)
        return row

    def test_hostile_output_is_rejected_and_not_cached(self):
        self.consent()
        deep = "[" * 100000 + "]" * 100000
        cases = {
            "not json": "not json",
            "list payload": "[]",
            "tasks not list": json.dumps({"tasks": {}}),
            "row not object": json.dumps({"tasks": [5]}),
            "prompt int": json.dumps({"tasks": [self.good_row(prompt=5)]}),
            "prompt list": json.dumps({"tasks": [self.good_row(prompt=["x"])]}),
            "idx string": json.dumps({"tasks": [self.good_row(idx="1")]}),
            "idx bool": json.dumps({"tasks": [self.good_row(idx=True)]}),
            "data list": json.dumps({"tasks": [self.good_row(data=[])]}),
            "nan": '{"tasks": [{"idx": 0, "key": "k", "name": "n", "prompt": "p", '
                   '"system_prompt": null, "data": {"x": NaN}}]}',
            "deep": deep,
        }
        for label, stdout in cases.items():
            with self.subTest(label):
                result = self.assert_rejected(stdout)
                self.assertEqual(result["error"], "probe printed invalid output")

    def test_deeply_nested_data_is_rejected(self):
        self.consent()
        data = {"a": 1}
        for _ in range(500):
            data = {"a": data}
        self.assert_rejected(json.dumps({"tasks": [self.good_row(data=data)]}))

    def test_noisy_stdout_error_is_not_a_stderr_line(self):
        self.consent()
        result = self.assert_rejected("loading...\n" + self.rows())
        self.assertEqual(result["error"], "probe printed invalid output")

    def test_stderr_line_is_stripped_of_control_characters(self):
        self.consent()
        run = mock.Mock(return_value=_proc(1, "", "\x1b[31mBoom\x1b[0m\x07\r\n"))
        self.assertEqual(tbvf.tasks(self.dir, 10, run=run)["error"], "Boom")

    def test_rows_beyond_limit_are_dropped(self):
        self.consent()
        rows = [self.good_row(idx=i) for i in range(5)]
        run = mock.Mock(return_value=_proc(0, json.dumps({"tasks": rows, "truncated": False})))
        result = tbvf.tasks(self.dir, 2, run=run)
        self.assertEqual(len(result["tasks"]), 2)
        self.assertTrue(result["truncated"])

    def write_cache(self, content, limit=10):
        (self.dir / "tasks.json").write_text(
            content if isinstance(content, str) else json.dumps(content))

    def test_bad_cache_is_ignored_and_reprobed(self):
        self.consent()
        good = {"env": "o/mini@0.2.0", "limit": 10, "truncated": False, "error": None}
        bad = {
            "list": [],
            "limit only": {"limit": 10},
            "wrong row": dict(good, tasks=[{"idx": "x"}]),
            "garbage": "{nope",
            "no env": {"limit": 10, "truncated": False, "error": None, "tasks": []},
        }
        for label, content in bad.items():
            with self.subTest(label):
                self.write_cache(content)
                run = mock.Mock(return_value=_proc(0, self.rows()))
                result = tbvf.tasks(self.dir, 10, run=run)
                run.assert_called_once()
                self.assertEqual(len(result["tasks"]), 2)

    def test_cache_not_served_without_consent(self):
        self.consent()
        tbvf.tasks(self.dir, 10, run=mock.Mock(return_value=_proc(0, self.rows())))
        (self.dir / "consented").unlink()
        run = mock.Mock()
        result = tbvf.tasks(self.dir, 10, run=run)
        self.assertIn("consent", result["error"])
        self.assertEqual(result["tasks"], [])
        run.assert_not_called()

    def test_cache_write_failure_is_not_a_crash(self):
        self.consent()
        with mock.patch.object(os, "replace", side_effect=OSError("disk")):
            result = tbvf.tasks(self.dir, 10, run=mock.Mock(return_value=_proc(0, self.rows())))
        self.assertIsNone(result["error"])
        self.assertFalse((self.dir / "tasks.json").exists())
        self.assertEqual([p.name for p in self.dir.iterdir() if p.name.startswith(".tasks")], [])

    def test_install_and_tasks_handlers_check_tools_even_when_cached(self):
        cache = self.tmp / "cache"
        target = cache / "envs" / "x__mini-env@0.2.0"
        shutil.copytree(V1ENV, target / "src")
        for sub in ("install", "tasks"):
            err = io.StringIO()
            with mock.patch.dict(os.environ, {"BENCHTOP_VF_CACHE": str(cache)}), \
                    mock.patch.object(tbvf, "tool_check", return_value="uv is not on PATH") as tc, \
                    contextlib.redirect_stderr(err):
                code = tbvf.main([sub, "x/mini-env", "-y"])
            self.assertEqual(code, 1, sub)
            tc.assert_called_once_with(("prime", "uv"))
            self.assertFalse((target / "consented").exists(), sub)

    def test_legacy_is_read_only_and_runs_nothing(self):
        legacy = self.tmp / "o__old@0.1.3"
        shutil.copytree(LEGACYENV, legacy / "src")
        run = mock.Mock()
        result = tbvf.tasks(legacy, 10, run=run)
        self.assertEqual(result["error"], "old API: tasks are read-only for now")
        self.assertEqual(result["tasks"], [])
        run.assert_not_called()

    def test_tasks_without_consent_never_runs(self):
        run = mock.Mock()
        result = tbvf.tasks(self.dir, 10, run=run)
        self.assertIn("consent", result["error"])
        run.assert_not_called()

    def test_main_tasks_without_consent_never_runs(self):
        cache = self.tmp / "cache"
        target = cache / "envs" / "x__mini-env@0.2.0"
        shutil.copytree(V1ENV, target / "src")
        err = io.StringIO()
        with mock.patch.dict(os.environ, {"BENCHTOP_VF_CACHE": str(cache)}), \
                mock.patch.object(tbvf, "tool_check", return_value=None), \
                mock.patch.object(sys.stdin, "isatty", return_value=False), \
                mock.patch.object(tbvf, "install") as install, \
                mock.patch.object(tbvf, "tasks") as tasks, \
                contextlib.redirect_stderr(err):
            code = tbvf.main(["tasks", "x/mini-env"])
        self.assertEqual(code, 1)
        install.assert_not_called()
        tasks.assert_not_called()
        self.assertFalse((target / "consented").exists())

    def test_main_tasks_text_output(self):
        cache = self.tmp / "cache"
        target = cache / "envs" / "x__mini-env@0.2.0"
        shutil.copytree(V1ENV, target / "src")
        out = io.StringIO()
        real = tbvf.tasks
        fake_run = mock.Mock(return_value=_proc(0, self.rows()))
        with mock.patch.dict(os.environ, {"BENCHTOP_VF_CACHE": str(cache)}), \
                mock.patch.object(tbvf, "tool_check", return_value=None), \
                mock.patch.object(tbvf, "install", return_value=None), \
                mock.patch.object(tbvf, "tasks",
                                  side_effect=lambda *a, **k: real(*a, run=fake_run, **k)), \
                contextlib.redirect_stderr(io.StringIO()), contextlib.redirect_stdout(out):
            code = tbvf.main(["tasks", "x/mini-env", "-y"])
        self.assertEqual(code, 0)
        self.assertIn("1  sum-1", out.getvalue())
        self.assertIn("    What  is\n    0+0?", out.getvalue())
        self.assertTrue((target / "consented").exists())


if __name__ == "__main__":
    unittest.main()
