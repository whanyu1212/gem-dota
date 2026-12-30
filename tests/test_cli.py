"""Tests for gem CLI entrypoint."""

from __future__ import annotations

from pathlib import Path

import pytest

from gem.cli import main
from gem.results.models import ParsedMatch


def _mock_match() -> ParsedMatch:
    match = ParsedMatch(match_id=123)
    pp = match.players[0]
    pp.hero_name = "npc_dota_hero_axe"
    pp.team = 2
    pp.times = [3000]
    pp.gold_t = [1500]
    pp.lh_t = [25]
    return match


class TestCli:
    def test_python_m_adapter_uses_cli_main(self):
        import gem.__main__ as module_main
        import gem.cli as cli

        assert module_main.main is cli.main

    def test_summary_format_default_is_backward_compatible(self, monkeypatch, capsys):
        import gem.cli as cli

        monkeypatch.setattr("sys.argv", ["gem", "fake.dem"])
        monkeypatch.setattr(cli, "parse", lambda path: _mock_match())

        main()

        out = capsys.readouterr().out
        assert "██████" in out
        assert "Parsing fake.dem" in out
        assert "hero kills" in out
        assert "npc_dota_hero_axe" in out

    @pytest.mark.parametrize(
        ("duration", "ticks", "expected"),
        [
            (1516, [27000, 72242], "25:16"),
            (1516, [], "25:16"),
            (29, [], "0:29"),
            (0, [27000, 72242], "?"),
            (0, [], "?"),
        ],
    )
    def test_summary_displays_match_duration(self, monkeypatch, capsys, duration, ticks, expected):
        import gem.cli as cli

        match = _mock_match()
        match.duration = duration
        match.game_start_tick = 27000
        match.game_end_tick = 72242
        match.players[0].times = ticks
        monkeypatch.setenv("COLUMNS", "180")
        monkeypatch.setattr("sys.argv", ["gem", "fake.dem", "--quiet"])
        monkeypatch.setattr(cli, "parse", lambda path: match)

        main()

        assert f"duration {expected}\n" in capsys.readouterr().out

    def test_json_format_prints_to_stdout_without_output(self, monkeypatch, capsys):
        import gem.cli as cli

        called: dict[str, object] = {}

        def _fake_parse_to_json(
            path,
            *,
            analyze=False,
            include_combat_log=True,
            include_entity_visibility=True,
            indent=None,
        ):
            called["analyze"] = analyze
            called["include_combat_log"] = include_combat_log
            called["include_entity_visibility"] = include_entity_visibility
            called["indent"] = indent
            return '{"match_id": 321}'

        monkeypatch.setattr("sys.argv", ["gem", "fake.dem", "--format", "json"])
        monkeypatch.setattr(cli, "parse_to_json", _fake_parse_to_json)

        main()

        out = capsys.readouterr().out
        assert '{"match_id": 321}' in out
        assert called == {
            "analyze": False,
            "include_combat_log": True,
            "include_entity_visibility": True,
            "indent": None,
        }

    def test_json_format_writes_to_file_when_output_given(self, monkeypatch, tmp_path):
        import gem.cli as cli

        out_file = tmp_path / "out.json"
        monkeypatch.setattr(
            "sys.argv",
            ["gem", "fake.dem", "--format", "json", "--output", str(out_file)],
        )
        monkeypatch.setattr(
            cli,
            "parse_to_json",
            lambda path, **kwargs: '{"match_id": 321}',
        )

        main()

        assert out_file.exists()
        assert out_file.read_text(encoding="utf-8") == '{"match_id": 321}'

    @pytest.mark.parametrize("indent", [0, 2])
    def test_json_indent_flag_forwards_value(self, monkeypatch, capsys, indent):
        import gem.cli as cli

        called: dict[str, object] = {}

        def _fake_parse_to_json(path, **kwargs):
            called.update(kwargs)
            return '{\n  "match_id": 321\n}'

        monkeypatch.setattr(
            "sys.argv", ["gem", "fake.dem", "--format", "json", "--indent", str(indent)]
        )
        monkeypatch.setattr(cli, "parse_to_json", _fake_parse_to_json)

        main()

        assert called["indent"] == indent
        assert '"match_id": 321' in capsys.readouterr().out

    def test_json_stream_exclusion_flags_forward_to_parse_to_json(self, monkeypatch, capsys):
        import gem.cli as cli

        called: dict[str, object] = {}

        def _fake_parse_to_json(path, **kwargs):
            called.update(kwargs)
            return '{"match_id": 321}'

        monkeypatch.setattr(
            "sys.argv",
            [
                "gem",
                "fake.dem",
                "--format",
                "json",
                "--no-combat-log",
                "--no-entity-visibility",
            ],
        )
        monkeypatch.setattr(cli, "parse_to_json", _fake_parse_to_json)

        main()

        assert called["include_combat_log"] is False
        assert called["include_entity_visibility"] is False
        assert '{"match_id": 321}' in capsys.readouterr().out

    @pytest.mark.parametrize("flag", ["--no-combat-log", "--no-entity-visibility"])
    def test_json_stream_flags_require_json_format(self, monkeypatch, capsys, flag):
        monkeypatch.setattr("sys.argv", ["gem", "fake.dem", flag])

        with pytest.raises(SystemExit) as exc:
            main()

        assert exc.value.code == 2
        assert f"{flag} requires --format json" in capsys.readouterr().err

    def test_indent_flag_requires_json_format(self, monkeypatch, capsys):
        monkeypatch.setattr("sys.argv", ["gem", "fake.dem", "--indent", "2"])

        with pytest.raises(SystemExit) as exc:
            main()

        assert exc.value.code == 2
        assert "--indent requires --format json" in capsys.readouterr().err

    def test_indent_flag_rejects_negative_value(self, monkeypatch, capsys):
        monkeypatch.setattr("sys.argv", ["gem", "fake.dem", "--format", "json", "--indent", "-1"])

        with pytest.raises(SystemExit) as exc:
            main()

        assert exc.value.code == 2
        assert "--indent must be a non-negative integer" in capsys.readouterr().err

    def test_invalid_flags_skip_banner_and_progress(self, monkeypatch, capsys, tmp_path):
        import gem.cli as cli

        started = False

        def _fail_progress(*args, **kwargs):
            nonlocal started
            started = True
            raise AssertionError("Progress should not start on invalid CLI flags")

        monkeypatch.setattr(cli, "Progress", _fail_progress)
        monkeypatch.setattr(
            "sys.argv",
            [
                "gem",
                "fake.dem",
                "--format",
                "json",
                "--output",
                str(tmp_path / "out.json"),
                "--indent",
                "-1",
                "--progress",
            ],
        )

        with pytest.raises(SystemExit) as exc:
            main()

        assert exc.value.code == 2
        captured = capsys.readouterr()
        assert not started
        assert "██████" not in captured.out
        assert "--indent must be a non-negative integer" in captured.err

    def test_json_analysis_flag_reaches_parse_to_json(self, monkeypatch, capsys):
        import gem.cli as cli

        called: dict[str, object] = {}

        def _fake_parse_to_json(path, **kwargs):
            called.update(kwargs)
            return '{"match_id": 321, "analysis": {}}'

        monkeypatch.setattr("sys.argv", ["gem", "fake.dem", "--format", "json", "--analysis"])
        monkeypatch.setattr(cli, "parse_to_json", _fake_parse_to_json)

        main()

        assert called == {
            "analyze": True,
            "include_combat_log": True,
            "include_entity_visibility": True,
            "indent": None,
        }
        assert '"analysis"' in capsys.readouterr().out

    def test_analysis_flag_requires_json_format(self, monkeypatch, capsys):
        monkeypatch.setattr("sys.argv", ["gem", "fake.dem", "--analysis"])

        with pytest.raises(SystemExit) as exc:
            main()

        assert exc.value.code == 2
        assert "--analysis requires --format json" in capsys.readouterr().err

    def test_parquet_requires_output(self, monkeypatch, capsys):
        monkeypatch.setattr("sys.argv", ["gem", "fake.dem", "--format", "parquet"])

        with pytest.raises(SystemExit) as exc:
            main()

        assert exc.value.code == 2
        err = capsys.readouterr().err
        assert "--output is required" in err

    def test_parquet_calls_parse_to_parquet(self, monkeypatch, tmp_path, capsys):
        import gem.cli as cli

        out_dir = tmp_path / "pq"
        called: dict[str, object] = {}

        def _fake_parse_to_parquet(path, output_dir, *, include, tables=None):
            called["path"] = path
            called["output_dir"] = output_dir
            called["include"] = include
            called["tables"] = tables
            return [Path(output_dir) / "player_summary.parquet"]

        monkeypatch.setattr(
            "sys.argv",
            [
                "gem",
                "fake.dem",
                "--format",
                "parquet",
                "--output",
                str(out_dir),
                "--include",
                "analysis",
                "--tables",
                "player_summary,match",
                "--tables",
                "wards",
            ],
        )
        monkeypatch.setattr(cli, "parse_to_parquet", _fake_parse_to_parquet)

        main()

        assert called["path"] == "fake.dem"
        assert Path(str(called["output_dir"])) == out_dir
        assert called["include"] == ["analysis"]
        assert called["tables"] == ["match", "player_summary", "wards"]
        out = capsys.readouterr().out
        assert "Wrote 1 parquet file(s)" in out

    def test_tables_flag_requires_parquet_format(self, monkeypatch, capsys):
        monkeypatch.setattr("sys.argv", ["gem", "fake.dem", "--tables", "match"])

        with pytest.raises(SystemExit) as exc:
            main()

        assert exc.value.code == 2
        assert "--tables requires --format parquet" in capsys.readouterr().err

    @pytest.mark.parametrize(
        "argv_tail",
        [
            ["fake.dem", "--format", "parquet", "--output", "out", "--tables", "no_such_table"],
            ["fake.dem", "--format", "parquet", "--output", "out", "--tables", "match[/]"],
            ["fake.dem", "--format", "parquet", "--output", "out", "--tables", "match,"],
            ["batch", "replays", "--output", "out", "--tables", "no_such_table"],
        ],
    )
    def test_tables_flag_rejects_invalid_names_before_banner(self, monkeypatch, capsys, argv_tail):
        monkeypatch.setattr("sys.argv", ["gem", *argv_tail])

        with pytest.raises(SystemExit) as exc:
            main()

        assert exc.value.code == 2
        captured = capsys.readouterr()
        assert "██████" not in captured.out
        assert "Error:" in captured.err

    def test_batch_forwards_groups_and_workers(self, monkeypatch, tmp_path, capsys):
        import gem.replays.batch as batch

        called: dict[str, object] = {}

        def _fake_parse_many_to_parquet(source, output_dir, **kwargs):
            called["source"] = source
            called["include"] = kwargs["include"]
            called["tables"] = kwargs["tables"]
            called["workers"] = kwargs["workers"]
            return [Path(output_dir) / "a" / "combat_log.parquet"]

        monkeypatch.setattr(batch, "parse_many_to_parquet", _fake_parse_many_to_parquet)
        monkeypatch.setattr(
            "sys.argv",
            [
                "gem",
                "batch",
                str(tmp_path),
                "--output",
                str(tmp_path / "out"),
                "--workers",
                "2",
                "--include",
                "analysis",
                "--include",
                "opendota",
                "--tables",
                "match,player_summary",
            ],
        )

        main()

        assert called["source"] == tmp_path
        assert called["include"] == ["analysis", "opendota"]
        assert called["tables"] == ["match", "player_summary"]
        assert called["workers"] == 2
        assert "Wrote 1 parquet file(s)" in capsys.readouterr().out

    def test_batch_rejects_removed_backend(self, monkeypatch, tmp_path, capsys):
        monkeypatch.setattr(
            "sys.argv",
            ["gem", "batch", str(tmp_path), "--output", str(tmp_path), "--backend", "python"],
        )

        with pytest.raises(SystemExit) as exc:
            main()

        assert exc.value.code == 2
        assert "unrecognized arguments: --backend" in capsys.readouterr().err

    def test_batch_rejects_removed_dataframe_format(self, monkeypatch, tmp_path, capsys):
        monkeypatch.setattr(
            "sys.argv",
            ["gem", "batch", str(tmp_path), "--format", "dataframe", "--output", str(tmp_path)],
        )

        with pytest.raises(SystemExit) as exc:
            main()

        assert exc.value.code == 2
        assert "invalid choice: 'dataframe'" in capsys.readouterr().err

    def test_quiet_suppresses_banner_and_parsing_line(self, monkeypatch, capsys):
        import gem.cli as cli

        monkeypatch.setattr("sys.argv", ["gem", "fake.dem", "--quiet"])
        monkeypatch.setattr(cli, "parse", lambda path: _mock_match())

        main()

        out = capsys.readouterr().out
        assert "██████" not in out
        assert "Parsing fake.dem" not in out
        assert "npc_dota_hero_axe" in out

    def test_no_banner_hides_only_banner(self, monkeypatch, capsys):
        import gem.cli as cli

        monkeypatch.setattr("sys.argv", ["gem", "fake.dem", "--no-banner"])
        monkeypatch.setattr(cli, "parse", lambda path: _mock_match())

        main()

        out = capsys.readouterr().out
        assert "██████" not in out
        assert "Parsing fake.dem" in out
        assert "hero kills" in out

    def test_progress_prints_phase_messages(self, monkeypatch, capsys):
        import gem.cli as cli

        monkeypatch.setattr("sys.argv", ["gem", "fake.dem", "--progress"])
        monkeypatch.setattr(cli, "parse", lambda path: _mock_match())

        main()

        out = capsys.readouterr().out
        # Rich Progress in non-TTY mode prints the completed task description after stop()
        assert "Parsing replay" in out
        assert "Rendering summary" in out

    def test_timings_prints_summary(self, monkeypatch, capsys):
        import gem.cli as cli

        monkeypatch.setattr("sys.argv", ["gem", "fake.dem", "--timings"])
        monkeypatch.setattr(cli, "parse", lambda path: _mock_match())

        main()

        out = capsys.readouterr().out
        assert "Timing summary" in out
        assert "Parsing replay" in out
        assert "Rendering summary" in out
        assert "Total" in out

    def test_json_timings_go_to_stderr_when_stdout_contains_payload(self, monkeypatch, capsys):
        import gem.cli as cli

        monkeypatch.setattr("sys.argv", ["gem", "fake.dem", "--format", "json", "--timings"])
        monkeypatch.setattr(cli, "parse_to_json", lambda path, **kwargs: '{"match_id": 321}')

        main()

        captured = capsys.readouterr()
        assert captured.out.strip() == '{"match_id": 321}'
        assert "Timing summary" in captured.err

    def test_help_includes_examples(self, monkeypatch, capsys):
        monkeypatch.setattr("sys.argv", ["gem", "--help"])

        with pytest.raises(SystemExit) as exc:
            main()

        assert exc.value.code == 0
        out = capsys.readouterr().out
        assert "Examples:" in out
        assert "python -m gem match.dem --format json" in out
