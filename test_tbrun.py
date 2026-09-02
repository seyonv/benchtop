#!/usr/bin/env python3
"""Tests for tbrun. Run with: python3 test_tbrun.py"""

import json
import tempfile
import sys
import unittest
from unittest import mock
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))

import tbrun

REPO = Path(__file__).resolve().parent
FIXTURE = Path(__file__).resolve().parent / "testdata" / "interrupted-oracle-result.json"


class TestDescribeAgent(unittest.TestCase):
    def test_oracle_is_flagged_as_using_no_model(self):
        info = tbrun.describe_agent("oracle")
        self.assertFalse(info.uses_llm)
        self.assertIn("reference solution", info.summary)

    def test_nop_is_flagged_as_using_no_model(self):
        self.assertFalse(tbrun.describe_agent("nop").uses_llm)

    def test_known_llm_agent(self):
        info = tbrun.describe_agent("terminus-2")
        self.assertTrue(info.uses_llm)

    def test_import_path_is_your_own_harness(self):
        info = tbrun.describe_agent("my_harness.adapter:MyAgent")
        self.assertTrue(info.uses_llm)
        self.assertTrue(info.is_custom)
        self.assertIn("your own", info.summary.lower())

    def test_unknown_plain_name_is_assumed_to_use_a_model(self):
        info = tbrun.describe_agent("some-new-agent")
        self.assertTrue(info.uses_llm)
        self.assertFalse(info.is_custom)


class TestBuildArgv(unittest.TestCase):
    def test_minimal(self):
        argv = tbrun.build_argv(dataset="ds", agent="oracle", model=None,
                                n_concurrent=2, n_attempts=1, jobs_dir="jobs")
        self.assertEqual(argv[:3], ["harbor", "run", "-d"])
        self.assertIn("oracle", argv)
        self.assertNotIn("-m", argv)

    def test_model_is_passed_through(self):
        argv = tbrun.build_argv(dataset="ds", agent="terminus-2",
                                model="claude-haiku-4-5", n_concurrent=4,
                                n_attempts=1, jobs_dir="jobs")
        self.assertIn("-m", argv)
        self.assertEqual(argv[argv.index("-m") + 1], "claude-haiku-4-5")

    def test_model_is_dropped_for_agents_that_ignore_it(self):
        argv = tbrun.build_argv(dataset="ds", agent="oracle",
                                model="claude-haiku-4-5", n_concurrent=2,
                                n_attempts=1, jobs_dir="jobs")
        self.assertNotIn("-m", argv)

    def test_n_attempts_only_emitted_when_above_one(self):
        base = dict(dataset="ds", agent="oracle", model=None,
                    n_concurrent=2, jobs_dir="jobs")
        self.assertNotIn("-k", tbrun.build_argv(n_attempts=1, **base))
        self.assertIn("-k", tbrun.build_argv(n_attempts=3, **base))

    def test_extra_args_are_appended_verbatim(self):
        argv = tbrun.build_argv(dataset="ds", agent="oracle", model=None,
                                n_concurrent=2, n_attempts=1, jobs_dir="jobs",
                                extra=["--debug"])
        self.assertEqual(argv[-1], "--debug")


class TestSummarize(unittest.TestCase):
    """Decodes a real interrupted oracle run, captured in testdata/."""

    @classmethod
    def setUpClass(cls):
        cls.summary = tbrun.summarize(json.loads(FIXTURE.read_text()))

    def test_splits_eval_key_into_agent_and_dataset(self):
        ev = self.summary.evals[0]
        self.assertEqual(ev.agent, "oracle")
        self.assertEqual(ev.dataset, "terminal-bench/terminal-bench-2-1")

    def test_buckets_tasks_by_reward(self):
        ev = self.summary.evals[0]
        self.assertEqual(len(ev.by_reward[1.0]), 13)
        self.assertEqual(ev.by_reward[0.0], ["qemu-alpine-ssh__sD3QG6r"])

    def test_collects_errored_tasks(self):
        ev = self.summary.evals[0]
        self.assertEqual(ev.errored, {"CancelledError": [
            "regex-chess__mWknnxR", "pytorch-model-recovery__7zcufRY"]})

    def test_derives_the_mean_denominator_including_errors(self):
        ev = self.summary.evals[0]
        self.assertEqual(ev.reported_mean, 0.8125)
        self.assertEqual(ev.derived_numerator, 13.0)
        self.assertEqual(ev.derived_denominator, 16)
        self.assertTrue(ev.reconciles)

    def test_reconciles_is_false_when_arithmetic_disagrees(self):
        doctored = {
            "n_total_trials": 10,
            "stats": {"evals": {"x__y": {
                "metrics": [{"mean": 0.9}],
                "reward_stats": {"reward": {"1.0": ["a"], "0.0": ["b"]}},
                "exception_stats": {},
            }}},
        }
        ev = tbrun.summarize(doctored).evals[0]
        self.assertEqual(ev.derived_denominator, 2)
        self.assertFalse(ev.reconciles)

    def test_run_level_counts(self):
        s = self.summary
        self.assertEqual(s.n_total, 89)
        self.assertEqual(s.n_completed, 16)
        self.assertEqual(s.n_running, 2)
        self.assertEqual(s.n_pending, 71)
        self.assertFalse(s.finished)
        self.assertEqual(s.n_never_ran, 73)

    def test_missing_cost_is_none_not_zero(self):
        self.assertIsNone(self.summary.cost_usd)


class TestSummarizeEdgeCases(unittest.TestCase):
    def test_empty_result_does_not_crash(self):
        s = tbrun.summarize({})
        self.assertEqual(s.evals, [])
        self.assertEqual(s.n_total, 0)

    def test_finished_run_is_marked_finished(self):
        s = tbrun.summarize({"finished_at": "2026-08-31T18:07:41Z",
                             "n_total_trials": 1,
                             "stats": {"n_completed_trials": 1}})
        self.assertTrue(s.finished)
        self.assertEqual(s.n_never_ran, 0)

    def test_eval_key_without_separator_keeps_whole_string_as_agent(self):
        s = tbrun.summarize({"stats": {"evals": {"weird": {"metrics": []}}}})
        self.assertEqual(s.evals[0].agent, "weird")
        self.assertEqual(s.evals[0].dataset, "")


class TestRender(unittest.TestCase):
    def test_report_mentions_the_derivation_and_the_uncounted_tasks(self):
        text = tbrun.render_report(tbrun.summarize(json.loads(FIXTURE.read_text())))
        self.assertIn("13/16", text)
        self.assertIn("0.8125", text)
        self.assertIn("qemu-alpine-ssh", text)
        self.assertIn("INTERRUPTED", text)
        self.assertIn("73", text)

    def test_banner_says_no_llm_for_oracle(self):
        text = tbrun.render_banner(dataset="terminal-bench/terminal-bench-2-1",
                                   agent="oracle", model=None, n_concurrent=2,
                                   n_attempts=1, n_tasks=89, argv=["harbor"],
                                   checks=[])
        self.assertIn("no LLM", text)
        self.assertIn("$0.00", text)

    def test_banner_warns_when_a_model_is_given_to_an_agent_that_ignores_it(self):
        text = tbrun.render_banner(dataset="ds", agent="oracle",
                                   model="claude-haiku-4-5", n_concurrent=2,
                                   n_attempts=1, n_tasks=None, argv=["harbor"],
                                   checks=[])
        self.assertIn("ignored", text.lower())

    def test_banner_marks_a_custom_harness(self):
        text = tbrun.render_banner(dataset="ds", agent="pkg.mod:Cls",
                                   model="claude-haiku-4-5", n_concurrent=2,
                                   n_attempts=1, n_tasks=None, argv=["harbor"],
                                   checks=[])
        self.assertIn("your own", text.lower())


class TestBannerTaskCount(unittest.TestCase):
    """A filtered run must not claim it is running the whole dataset."""

    def _banner(self, extra):
        return tbrun.render_banner(dataset="humanevalfix", agent="oracle",
                                   model=None, n_concurrent=1, n_attempts=1,
                                   n_tasks=164, argv=["harbor"], checks=[],
                                   extra=extra)

    def test_unfiltered_run_reports_the_whole_dataset(self):
        self.assertIn("164", self._banner([]))
        self.assertNotIn("filtered", self._banner([]))

    def test_include_filter_is_flagged(self):
        self.assertIn("filtered", self._banner(["-i", "python-0"]))

    def test_task_cap_is_flagged(self):
        self.assertIn("filtered", self._banner(["-l", "20"]))

    def test_unrelated_flag_does_not_claim_a_filter(self):
        self.assertNotIn("filtered", self._banner(["--debug"]))


class TestPreflight(unittest.TestCase):
    def _auth(self, checks):
        return [c for c in checks if c.label == "auth"]

    def test_flags_missing_api_key_for_an_llm_agent(self):
        checks = tbrun.preflight("terminus-2", "claude-haiku-4-5", env={})
        auth = self._auth(checks)
        self.assertTrue(auth and not auth[0].ok)
        self.assertIn("ANTHROPIC_API_KEY", auth[0].detail)

    def test_passes_when_api_key_present(self):
        checks = tbrun.preflight("terminus-2", "claude-haiku-4-5",
                                 env={"ANTHROPIC_API_KEY": "sk-x"})
        auth = self._auth(checks)
        self.assertTrue(auth and auth[0].ok)

    def test_does_not_ask_for_a_key_when_the_agent_uses_no_model(self):
        self.assertFalse(self._auth(tbrun.preflight("oracle", None, env={})))

    def test_unknown_model_vendor_asks_for_nothing_specific(self):
        checks = tbrun.preflight("terminus-2", "some-local-model", env={})
        self.assertFalse(self._auth(checks))

    def test_mentions_env_var_it_will_set_for_codex_login(self):
        with tempfile.TemporaryDirectory() as home:
            auth = Path(home) / ".codex" / "auth.json"
            auth.parent.mkdir()
            auth.write_text("{}")
            checks = tbrun.preflight("codex", "gpt-5", env={}, home=Path(home))
        auth_checks = self._auth(checks)
        self.assertTrue(auth_checks and auth_checks[0].ok)
        self.assertIn("CODEX_FORCE_AUTH_JSON=1", auth_checks[0].detail)


class TestAuthStatus(unittest.TestCase):
    def _tmp_home(self, with_codex_login: bool) -> Path:
        home = Path(tempfile.mkdtemp())
        if with_codex_login:
            (home / ".codex").mkdir()
            (home / ".codex" / "auth.json").write_text("{}")
        return home

    def test_ollama_models_are_local_and_free(self):
        st = tbrun.auth_status("terminus-2", "ollama/qwen3:4b", env={})
        self.assertTrue(st.ok)
        self.assertIn("local", st.detail)

    def test_claude_code_prefers_subscription_oauth(self):
        st = tbrun.auth_status("claude-code", "claude-opus-5",
                               env={"CLAUDE_CODE_OAUTH_TOKEN": "sk-ant-oat"})
        self.assertTrue(st.ok)
        self.assertIn("subscription", st.detail)

    def test_oauth_does_not_help_other_harnesses(self):
        st = tbrun.auth_status("terminus-2", "claude-opus-5",
                               env={"CLAUDE_CODE_OAUTH_TOKEN": "sk-ant-oat"})
        self.assertFalse(st.ok)

    def test_codex_login_detected_via_auth_json(self):
        home = self._tmp_home(with_codex_login=True)
        st = tbrun.auth_status("codex", "gpt-5", env={}, home=home)
        self.assertTrue(st.ok)
        self.assertIn("codex login", st.detail)

    def test_codex_without_login_or_key_fails_plainly(self):
        home = self._tmp_home(with_codex_login=False)
        st = tbrun.auth_status("codex", "gpt-5", env={}, home=home)
        self.assertFalse(st.ok)
        self.assertIn("codex login", st.detail)

    def test_ollama_prefix_never_demands_a_key(self):
        self.assertIsNone(tbrun.key_var_for("ollama/gpt-oss:20b"))
        self.assertIsNone(tbrun.key_var_for("ollama/qwen3:4b"))


class TestLaunchEnv(unittest.TestCase):
    def _tmp_home(self, with_codex_login: bool) -> Path:
        home = Path(tempfile.mkdtemp())
        if with_codex_login:
            (home / ".codex").mkdir()
            (home / ".codex" / "auth.json").write_text("{}")
        return home

    def test_codex_login_forces_auth_json_even_with_a_key_set(self):
        home = self._tmp_home(with_codex_login=True)
        env = tbrun.launch_env("codex", env={"OPENAI_API_KEY": "sk-x"}, home=home)
        self.assertEqual(env, {"CODEX_FORCE_AUTH_JSON": "1"})

    def test_claude_code_oauth_forced_only_without_api_key(self):
        home = self._tmp_home(with_codex_login=False)
        env = tbrun.launch_env("claude-code",
                               env={"CLAUDE_CODE_OAUTH_TOKEN": "t"}, home=home)
        self.assertEqual(env, {"CLAUDE_FORCE_OAUTH": "1"})
        env = tbrun.launch_env(
            "claude-code",
            env={"CLAUDE_CODE_OAUTH_TOKEN": "t", "ANTHROPIC_API_KEY": "sk"},
            home=home)
        self.assertEqual(env, {})

    def test_other_harnesses_get_nothing(self):
        home = self._tmp_home(with_codex_login=True)
        self.assertEqual(tbrun.launch_env("terminus-2", env={}, home=home), {})


class TestJobsDir(unittest.TestCase):
    def test_default_jobs_dir_is_next_to_the_repo_not_the_cwd(self):
        self.assertEqual(Path(tbrun.DEFAULT_JOBS_DIR), REPO / "jobs")

    def test_default_is_absolute_so_tbrun_works_from_any_directory(self):
        self.assertTrue(Path(tbrun.DEFAULT_JOBS_DIR).is_absolute())


class TestOverview(unittest.TestCase):
    def setUp(self):
        self.text = tbrun.render_overview()

    def test_explains_the_three_slots(self):
        for slot in ("{dataset}", "{harness}", "{model}"):
            self.assertIn(slot, self.text)

    def test_warns_about_the_silent_oracle_default(self):
        self.assertIn("oracle", self.text)
        self.assertIn("no LLM", self.text)

    def test_lists_runnable_example_commands(self):
        self.assertIn("tbrun run -a oracle", self.text)
        self.assertIn("tbrun report", self.text)

    def test_points_at_the_interactive_menu(self):
        self.assertIn("tbrun menu", self.text)


class TestMenu(unittest.TestCase):
    def test_menu_lists_numbered_choices_and_a_quit(self):
        text = tbrun.render_menu("terminal-bench/terminal-bench-2-1")
        for n in ("1", "2", "3", "4", "5"):
            self.assertIn(f"[{n}]", text)
        self.assertIn("[q]", text)

    def test_menu_names_the_benchmark_currently_selected(self):
        text = tbrun.render_menu("humanevalfix")
        self.assertIn("humanevalfix", text)

    def test_menu_offers_switching_benchmark(self):
        text = tbrun.render_menu("humanevalfix").lower()
        self.assertIn("benchmark", text)


class TestLayout(unittest.TestCase):
    """The paths tbrun and tbtui resolve at runtime, relative to this file.

        tbrun.py ─┬─ datasets.json   read by tbrun (CATALOG_PATH)
                  │                  and by tbtui (data.rs, ../datasets.json)
                  └─ tbtui/ ─ Cargo.toml   built on demand by `tbrun start`

    Neither read raises if the file has moved: tbrun falls back to a builtin
    list, tbtui to an empty one, so a broken layout shows up as a dataset
    picker with nothing in it rather than an error. Hence these.
    """

    def test_tbtui_sources_sit_where_tbrun_start_looks_for_them(self):
        tool_dir, _binary = tbrun.tbtui_paths()
        self.assertTrue((tool_dir / "Cargo.toml").is_file(),
                        f"`tbrun start` would fail: no Cargo.toml under {tool_dir}")

    def test_tbtui_finds_the_same_catalog_tbrun_does(self):
        # data.rs:431 - Path::new(env!("CARGO_MANIFEST_DIR")).join("../datasets.json")
        tool_dir, _binary = tbrun.tbtui_paths()
        self.assertEqual((tool_dir / ".." / "datasets.json").resolve(),
                         tbrun.CATALOG_PATH.resolve())


class TestCatalog(unittest.TestCase):
    def test_catalog_file_sits_next_to_tbrun(self):
        self.assertTrue((REPO / "datasets.json").is_file())

    def test_every_entry_has_a_name_and_an_explanation(self):
        for d in tbrun.dataset_catalog():
            self.assertTrue(d.name)
            self.assertTrue(d.what, f"{d.name} has no explanation")
            self.assertGreater(d.tasks, 0)

    def test_the_default_dataset_is_in_the_catalog(self):
        names = [d.name for d in tbrun.dataset_catalog()]
        self.assertIn(tbrun.DEFAULT_DATASET, names)

    def test_carries_the_python_benchmarks(self):
        names = [d.name for d in tbrun.dataset_catalog()]
        for expected in ("humanevalfix", "gso", "algotune", "swebench-verified"):
            self.assertIn(expected, names)

    def test_rendered_catalog_is_numbered_and_explains_each_entry(self):
        text = tbrun.render_datasets("humanevalfix")
        self.assertIn("[1]", text)
        self.assertIn("humanevalfix", text)
        self.assertIn("check() passes", text)

    def test_rendered_catalog_marks_the_current_selection(self):
        text = tbrun.render_datasets("gso")
        marked = [ln for ln in text.splitlines() if "gso" in ln]
        self.assertTrue(marked)
        self.assertTrue(any("*" in ln for ln in marked),
                        "current dataset is not marked in the listing")


class TestCachePathResolution(unittest.TestCase):
    """count_cached_tasks used to hardcode terminal-bench's version suffix."""

    def _cache(self, root: Path, dataset_dir: str, n_tasks: int) -> None:
        for i in range(n_tasks):
            task = root / dataset_dir / f"task-{i}"
            task.mkdir(parents=True)
            (task / "task.toml").write_text("version = '1.0'\n")

    def test_counts_a_dataset_that_is_not_terminal_bench(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._cache(root, "humanevalfix", 3)
            self.assertEqual(tbrun.count_cached_tasks("humanevalfix", root), 3)

    def test_ignores_a_version_suffix(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._cache(root, "humanevalfix", 2)
            self.assertEqual(tbrun.count_cached_tasks("humanevalfix@1.0", root), 2)

    def test_matches_an_org_scoped_name_by_its_leaf(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._cache(root, "slopcodebench", 4)
            self.assertEqual(
                tbrun.count_cached_tasks("gabeorlanski/slopcodebench", root), 4)

    def test_does_not_strip_a_real_part_of_a_name(self):
        """`swe-bench-2-1` must not be truncated to `swe-bench`."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._cache(root, "swe-bench", 5)
            self.assertIsNone(tbrun.count_cached_tasks("swe-bench-2-1", root))

    def test_uncached_dataset_returns_none(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.assertIsNone(tbrun.count_cached_tasks("gso", Path(tmp)))


class TestFlagPassthrough(unittest.TestCase):
    """The overview promises unknown flags reach harbor. They must."""

    def test_unknown_flag_reaches_harbor(self):
        args = tbrun.parse_args(["run", "-a", "oracle", "--debug"])
        self.assertIn("--debug", args.extra)

    def test_task_filter_reaches_harbor(self):
        args = tbrun.parse_args(["run", "-d", "humanevalfix", "-i", "python-0"])
        argv = tbrun.build_argv(args.dataset, args.agent, args.model,
                                args.n_concurrent, args.n_attempts,
                                args.jobs_dir, args.extra)
        self.assertEqual(argv[-2:], ["-i", "python-0"])

    def test_known_flags_are_still_parsed_not_passed_through(self):
        args = tbrun.parse_args(["run", "-a", "oracle", "-n", "8"])
        self.assertEqual(args.n_concurrent, 8)
        self.assertEqual(args.extra, [])

    def test_subcommands_without_passthrough_still_reject_junk(self):
        with self.assertRaises(SystemExit):
            tbrun.parse_args(["report", "--nonsense"])


class TestDownloadArgv(unittest.TestCase):
    def test_always_names_an_output_dir(self):
        """harbor download exports into the CWD unless -o says otherwise."""
        argv = tbrun.download_argv("humanevalfix")
        self.assertIn("-o", argv)
        target = Path(argv[argv.index("-o") + 1])
        self.assertTrue(str(target).endswith("harbor/tasks/packages"), target)

    def test_downloads_the_named_dataset(self):
        argv = tbrun.download_argv("gso")
        self.assertEqual(argv[:3], ["harbor", "download", "gso"])


class TestAgentsListing(unittest.TestCase):
    def test_separates_no_model_agents_from_llm_agents(self):
        text = tbrun.render_agents()
        self.assertIn("oracle", text)
        self.assertIn("terminus-2", text)
        self.assertIn("no model", text.lower())

    def test_mentions_the_custom_import_path_form(self):
        self.assertIn(":", tbrun.render_agents())
        self.assertIn("your own", tbrun.render_agents().lower())


AMD64 = ("# FROM python:3.9-slim-bookworm\n"
         "FROM swebench/sweb.eval.x86_64.django_1776_django-15098:latest\n"
         "WORKDIR /testbed\n")
ARM64 = AMD64.replace("x86_64", "arm64")


class TestCachedTaskDirs(unittest.TestCase):
    """Harbor writes two layouts and both turn up in an ordinary cache."""

    def _flat(self, root: Path, dataset: str, names: list[str]) -> None:
        for name in names:
            task = root / dataset / name
            task.mkdir(parents=True)
            (task / "task.toml").write_text("version = '1.0'\n")

    def _versioned(self, root: Path, dataset: str, names: list[str]) -> None:
        for i, name in enumerate(names):
            task = root / dataset / name / f"{i:064x}"
            task.mkdir(parents=True)
            (task / "task.toml").write_text("version = '1.0'\n")

    def test_finds_tasks_in_the_flat_layout(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._flat(root, "humanevalfix", ["python-0", "python-1"])
            found = tbrun.cached_task_dirs("humanevalfix", root)
            self.assertEqual([t.name for t in found], ["python-0", "python-1"])
            self.assertTrue((found[0].path / "task.toml").exists())

    def test_finds_tasks_in_the_versioned_layout(self):
        """terminal-bench nests task.toml under a content hash."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._versioned(root, "terminal-bench", ["make-doom", "fix-vuln"])
            found = tbrun.cached_task_dirs("terminal-bench", root)
            self.assertEqual(sorted(t.name for t in found),
                             ["fix-vuln", "make-doom"])
            # The path must be the hash dir, where environment/ actually lives.
            for task in found:
                self.assertTrue((task.path / "task.toml").exists())
                self.assertNotEqual(task.path.name, task.name)

    def test_count_is_built_on_the_same_walk(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._versioned(root, "terminal-bench", ["a", "b", "c"])
            self.assertEqual(tbrun.count_cached_tasks("terminal-bench", root), 3)


class TestRunScope(unittest.TestCase):
    """-i/-x/-l never reach tbrun's parser, so tbrun resolves them itself."""

    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        for name in ["python-0", "python-1", "java-0"]:
            task = self.root / "humanevalfix" / name
            task.mkdir(parents=True)
            (task / "task.toml").write_text("x = 1\n")
        self.addCleanup(self._tmp.cleanup)

    def scope(self, extra):
        return sorted(t.name for t in
                      tbrun.parse_run_scope("humanevalfix", extra, self.root))

    def test_no_flags_is_the_whole_dataset(self):
        self.assertEqual(self.scope([]), ["java-0", "python-0", "python-1"])

    def test_exact_include(self):
        self.assertEqual(self.scope(["-i", "python-0"]), ["python-0"])

    def test_glob_include(self):
        self.assertEqual(self.scope(["-i", "python-*"]),
                         ["python-0", "python-1"])

    def test_inline_value_form(self):
        self.assertEqual(self.scope(["--include-task-name=java-0"]), ["java-0"])

    def test_exclude_subtracts(self):
        self.assertEqual(self.scope(["-x", "python-*"]), ["java-0"])

    def test_n_tasks_widens_because_harbor_picks_the_order(self):
        """-l takes the first N in harbor's ordering, which tbrun cannot know."""
        self.assertEqual(self.scope(["-l", "1"]),
                         ["java-0", "python-0", "python-1"])

    def test_a_pattern_matching_nothing_widens_rather_than_emptying(self):
        """An empty scope would make 'all native' vacuously true."""
        self.assertEqual(self.scope(["-i", "nomatch-*"]),
                         ["java-0", "python-0", "python-1"])

    def test_excluding_everything_widens_too(self):
        self.assertEqual(self.scope(["-x", "*"]),
                         ["java-0", "python-0", "python-1"])

    def test_unrelated_flags_are_ignored(self):
        self.assertEqual(self.scope(["--debug", "-n", "4"]),
                         ["java-0", "python-0", "python-1"])


class TestNativeImageParsing(unittest.TestCase):
    def test_maps_an_amd64_swebench_base_to_arm64(self):
        self.assertEqual(
            tbrun.native_image_for(AMD64),
            "swebench/sweb.eval.arm64.django_1776_django-15098:latest")

    def test_ignores_a_commented_from_line(self):
        self.assertIsNone(tbrun.native_image_for(
            "# FROM swebench/sweb.eval.x86_64.django_1776_django-1:latest\n"))

    def test_ignores_a_non_swebench_base(self):
        self.assertIsNone(tbrun.native_image_for("FROM python:3.11-slim\n"))

    def test_an_already_native_dockerfile_has_nothing_to_map(self):
        self.assertIsNone(tbrun.native_image_for(ARM64))


class TestAllNativeAvailable(unittest.TestCase):
    def test_true_when_every_image_is_present(self):
        self.assertTrue(tbrun.all_native_available(["a", "b"], lambda i: True))

    def test_false_on_the_first_miss(self):
        seen = []

        def checker(image):
            seen.append(image)
            return image != "b"

        self.assertFalse(
            tbrun.all_native_available(["a", "b", "c"], checker, workers=1))

    def test_a_checker_that_raises_counts_as_missing(self):
        """Offline or rate-limited must not read as 'yes, go native'."""
        def checker(image):
            raise RuntimeError("rate limited")

        self.assertFalse(tbrun.all_native_available(["a"], checker))

    def test_no_images_is_not_a_yes(self):
        self.assertFalse(tbrun.all_native_available([], lambda i: True))


class TestRetargetNative(unittest.TestCase):
    """All-or-nothing: a run must not straddle two architectures."""

    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self.addCleanup(self._tmp.cleanup)

    def _task(self, name: str, dockerfile: str = AMD64) -> Path:
        env = self.root / "swebench-verified" / name / "environment"
        env.mkdir(parents=True)
        (env.parent / "task.toml").write_text("x = 1\n")
        (env / "Dockerfile").write_text(dockerfile)
        return env / "Dockerfile"

    def _retarget(self, **kw):
        kw.setdefault("checker", lambda image: True)
        kw.setdefault("root", self.root)
        return tbrun.retarget_native("swebench-verified", **kw)

    def test_rewrites_when_every_task_has_a_native_image(self):
        files = [self._task("a"), self._task("b")]
        with mock.patch.object(tbrun, "host_is_arm64", return_value=True):
            res = self._retarget()
        self.assertTrue(res.native)
        self.assertEqual(res.changed, 2)
        for f in files:
            self.assertIn("arm64", f.read_text())

    def test_leaves_everything_alone_when_one_image_is_missing(self):
        files = [self._task("a"), self._task("b")]
        with mock.patch.object(tbrun, "host_is_arm64", return_value=True):
            res = self._retarget(checker=lambda image: False)
        self.assertFalse(res.native)
        for f in files:
            self.assertIn("x86_64", f.read_text())

    def test_undoes_a_previous_rewrite_rather_than_leaving_a_mixed_run(self):
        """Half-native is worse than all-emulated: elapsed stops comparing."""
        already = self._task("a", ARM64)
        still = self._task("b", AMD64)
        with mock.patch.object(tbrun, "host_is_arm64", return_value=True):
            res = self._retarget(checker=lambda image: False)
        self.assertFalse(res.native)
        self.assertIn("x86_64", already.read_text())
        self.assertIn("x86_64", still.read_text())

    def test_is_idempotent(self):
        self._task("a")
        with mock.patch.object(tbrun, "host_is_arm64", return_value=True):
            first = self._retarget()
            second = self._retarget()
        self.assertEqual(first.changed, 1)
        self.assertEqual(second.changed, 0)
        self.assertTrue(second.native)

    def test_dry_run_writes_nothing(self):
        f = self._task("a")
        with mock.patch.object(tbrun, "host_is_arm64", return_value=True):
            res = self._retarget(dry_run=True)
        self.assertEqual(res.changed, 1)
        self.assertIn("x86_64", f.read_text())

    def test_revert_round_trips_byte_for_byte(self):
        f = self._task("a")
        original = f.read_text()
        with mock.patch.object(tbrun, "host_is_arm64", return_value=True):
            self._retarget()
            self.assertNotEqual(f.read_text(), original)
            res = self._retarget(revert=True)
        self.assertEqual(f.read_text(), original)
        self.assertEqual(res.changed, 1)
        self.assertFalse(res.native)

    def test_scope_narrows_what_is_considered(self):
        """One task with a native image goes native even when a sibling has none."""
        only = self._task("a")
        other = self._task("b")
        with mock.patch.object(tbrun, "host_is_arm64", return_value=True):
            res = self._retarget(extra=["-i", "a"])
        self.assertTrue(res.native)
        self.assertEqual(res.scope, 1)
        self.assertIn("arm64", only.read_text())
        self.assertIn("x86_64", other.read_text())

    def test_a_non_swebench_dataset_is_not_emulated(self):
        self._task("a", "FROM python:3.11-slim\n")
        with mock.patch.object(tbrun, "host_is_arm64", return_value=True):
            res = self._retarget()
        self.assertTrue(res.native)
        self.assertEqual(res.changed, 0)

    def test_an_x86_host_needs_no_retargeting(self):
        f = self._task("a")
        with mock.patch.object(tbrun, "host_is_arm64", return_value=False):
            res = self._retarget()
        self.assertTrue(res.native)
        self.assertIn("x86_64", f.read_text())

    def test_an_uncached_dataset_says_so(self):
        res = tbrun.retarget_native("gso", root=self.root,
                                    checker=lambda image: True)
        self.assertFalse(res.native)
        self.assertIn("not downloaded", res.reason)


class TestNativeCommand(unittest.TestCase):
    def test_native_takes_a_dataset_and_the_revert_flag(self):
        args = tbrun.parse_args(["native", "swebench-verified", "--revert"])
        self.assertEqual(args.dataset, "swebench-verified")
        self.assertTrue(args.revert)

    def test_native_forwards_a_task_filter_as_scope(self):
        args = tbrun.parse_args(["native", "swebench-verified", "-i", "astropy-1"])
        self.assertEqual(args.extra, ["-i", "astropy-1"])

    def test_the_substrate_is_a_banner_check(self):
        res = tbrun.NativeResult("d", 1, 0, 1, True, "retargeted 1 of 1 tasks")
        check = tbrun.native_check(res)
        self.assertEqual(check.label, "images")
        self.assertTrue(check.ok)
        self.assertIn("retargeted", check.detail)

class TestLocalPathRun(unittest.TestCase):
    """-d re-resolves the dataset and never sees a retargeted Dockerfile."""

    def test_default_still_names_the_dataset(self):
        argv = tbrun.build_argv("swebench-verified", "oracle", None, 2, 1, "jobs")
        self.assertEqual(argv[2:4], ["-d", "swebench-verified"])
        self.assertNotIn("-p", argv)

    def test_a_local_path_replaces_the_dataset_flag(self):
        argv = tbrun.build_argv("swebench-verified", "oracle", None, 2, 1, "jobs",
                                local_path=Path("/c/packages/swebench-verified"))
        self.assertEqual(argv[2:4], ["-p", "/c/packages/swebench-verified"])
        self.assertNotIn("-d", argv)

    def test_filters_still_ride_along(self):
        argv = tbrun.build_argv("swebench-verified", "oracle", None, 2, 1, "jobs",
                                extra=["-i", "astropy__astropy-13579"],
                                local_path=Path("/c/packages/swebench-verified"))
        self.assertEqual(argv[-2:], ["-i", "astropy__astropy-13579"])

class TestLocalDirIsAuthoritative(unittest.TestCase):
    """Retargeting is idempotent, so `changed > 0` is the wrong gate for -p."""

    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        env = self.root / "swebench-verified" / "a" / "environment"
        env.mkdir(parents=True)
        (env.parent / "task.toml").write_text("x = 1\n")
        (env / "Dockerfile").write_text(AMD64)
        self.addCleanup(self._tmp.cleanup)

    def _run(self):
        return tbrun.retarget_native("swebench-verified", root=self.root,
                                     checker=lambda image: True)

    def test_a_second_run_still_says_to_build_locally(self):
        with mock.patch.object(tbrun, "host_is_arm64", return_value=True):
            first = self._run()
            second = self._run()
        self.assertTrue(first.local)
        self.assertEqual(second.changed, 0)
        # The images are still arm64, so harbor must not re-resolve the dataset.
        self.assertTrue(second.local)

    def test_an_emulated_run_uses_the_plain_dataset_path(self):
        with mock.patch.object(tbrun, "host_is_arm64", return_value=True):
            res = tbrun.retarget_native("swebench-verified", root=self.root,
                                        checker=lambda image: False)
        self.assertFalse(res.local)

    def test_revert_hands_the_dataset_back_to_harbor(self):
        with mock.patch.object(tbrun, "host_is_arm64", return_value=True):
            self._run()
            res = tbrun.retarget_native("swebench-verified", root=self.root,
                                        revert=True, checker=lambda i: True)
        self.assertFalse(res.local)

class TestProviderPrefix(unittest.TestCase):
    """mini-swe-agent rejects a bare model name - after building the container."""

    def test_bare_name_is_flagged_for_mini_swe_agent(self):
        check = tbrun.provider_prefix_check("mini-swe-agent", "claude-sonnet-5")
        self.assertIsNotNone(check)
        self.assertFalse(check.ok)
        self.assertIn("anthropic/claude-sonnet-5", check.detail)

    def test_a_prefixed_name_is_fine(self):
        self.assertIsNone(
            tbrun.provider_prefix_check("mini-swe-agent",
                                        "anthropic/claude-sonnet-5"))

    def test_terminus_resolves_bare_names_itself(self):
        self.assertIsNone(
            tbrun.provider_prefix_check("terminus-2", "claude-sonnet-5"))

    def test_it_reaches_preflight(self):
        checks = tbrun.preflight("mini-swe-agent", "claude-sonnet-5", env={})
        self.assertTrue(any(c.label == "model id" for c in checks))

if __name__ == "__main__":
    unittest.main(verbosity=2)
