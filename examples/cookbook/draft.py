"""Cookbook recipe: Captains Mode draft order and lane conversion.

Joins ``ParsedMatch.draft`` with 10-minute net worth, OpenDota lane roles,
``lane_efficiency_pct``, and hero damage to compare opening picks (pick 1),
mid-draft picks (picks 2–4), and closing last-picks (pick 5) in Captains Mode
(``game_mode == 2``).

Non-Captains Mode replays (such as Ranked All Pick, where bans are global with
``team == 0`` and pick phases are simultaneous) are skipped.

Run on one replay or a folder of them:

    python examples/cookbook/draft.py match.dem
    python examples/cookbook/draft.py replays/*.dem
"""

from __future__ import annotations

import sys

import pandas as pd

import gem

CAPTAINS_MODE = 2
LANE_CHECK_S = 600.0
TICKS_PER_SECOND = 30

_LANE_NAMES = {
    1: "safe",
    2: "mid",
    3: "off",
    4: "jungle",
}

PICK_COLUMNS = [
    "match_id",
    "team",
    "pick_num",
    "phase",
    "hero",
    "lane",
    "core",
    "nw_10m",
    "lane_eff",
    "lane_nw_diff",
    "hero_dmg",
    "won",
]

BAN_COLUMNS = [
    "match_id",
    "team",
    "ban_num",
    "hero",
]


def _team_label(team: int) -> str:
    return "radiant" if team == 2 else "dire"


def _short_hero(name: str, hero_id: int) -> str:
    return name.removeprefix("npc_dota_hero_") if name else f"hero_{hero_id}"


def _geo_lane(team: int, lane_role: int) -> str | None:
    """Map (team, lane_role) to the shared geometric lane (top, mid, or bot)."""
    if lane_role == 2:
        return "mid"
    if (team == 2 and lane_role == 1) or (team == 3 and lane_role == 3):
        return "bot"
    if (team == 2 and lane_role == 3) or (team == 3 and lane_role == 1):
        return "top"
    return None


def _pick_phase(team_pick: int) -> str:
    if team_pick == 1:
        return "open"
    if team_pick == 5:
        return "close"
    return "mid"


def _ten_minute_tick(match: gem.ParsedMatch) -> int | None:
    if match.game_clock is not None:
        tick = match.game_clock.tick_at(LANE_CHECK_S)
        if tick is not None:
            return tick
    if match.game_start_tick is not None:
        return match.game_start_tick + int(LANE_CHECK_S) * TICKS_PER_SECOND
    return None


def draft_table(match: gem.ParsedMatch) -> pd.DataFrame:
    """Return one row per Captains Mode pick, joined with 10-minute lane stats.

    Returns an empty DataFrame for non-Captains Mode matches.
    """
    if match.game_mode != CAPTAINS_MODE:
        return pd.DataFrame(columns=PICK_COLUMNS)

    picks = sorted(
        (event for event in match.draft if event.is_pick and event.team in (2, 3)),
        key=lambda event: (event.team, event.slot_index),
    )
    if not picks:
        return pd.DataFrame(columns=PICK_COLUMNS)

    tick_10m = _ten_minute_tick(match)
    by_hero = {player.hero_name: player for player in match.players if player.hero_name}

    nw_by_player: dict[int, int] = {}
    lane_nw: dict[tuple[int, str], int] = {}
    for player in match.players:
        nw = (gem.net_worth_at(player, tick_10m) or 0) if tick_10m is not None else 0
        nw_by_player[player.player_id] = nw
        geo = _geo_lane(player.team, player.lane_role)
        if geo is not None:
            lane_nw[(player.team, geo)] = lane_nw.get((player.team, geo), 0) + nw

    core_ids: set[int] = set()
    for team in (2, 3):
        ranked = sorted(
            (player for player in match.players if player.team == team),
            key=lambda player: (-nw_by_player[player.player_id], player.player_id),
        )
        core_ids.update(player.player_id for player in ranked[:3])

    rows: list[dict[str, object]] = []
    for event in picks:
        team_pick = (event.slot_index % 5) + 1
        picked = by_hero.get(event.hero_name)
        if picked is None:
            continue
        nw_10m = nw_by_player[picked.player_id]
        geo = _geo_lane(picked.team, picked.lane_role)
        opp_team = 3 if picked.team == 2 else 2
        lane_nw_diff: int | None = None
        if geo is not None:
            lane_nw_diff = lane_nw.get((picked.team, geo), 0) - lane_nw.get((opp_team, geo), 0)
        won: bool | None = (
            None
            if match.radiant_win is None
            else (
                (match.radiant_win and picked.team == 2)
                or (not match.radiant_win and picked.team == 3)
            )
        )
        rows.append(
            {
                "match_id": match.match_id,
                "team": _team_label(picked.team),
                "pick_num": team_pick,
                "phase": _pick_phase(team_pick),
                "hero": _short_hero(event.hero_name, event.hero_id),
                "lane": _LANE_NAMES.get(picked.lane_role, "unknown"),
                "core": picked.player_id in core_ids,
                "nw_10m": nw_10m,
                "lane_eff": picked.lane_efficiency_pct,
                "lane_nw_diff": lane_nw_diff,
                "hero_dmg": picked.hero_damage,
                "won": won,
            }
        )

    return pd.DataFrame(rows, columns=PICK_COLUMNS)


def ban_table(match: gem.ParsedMatch) -> pd.DataFrame:
    """Return one row per Captains Mode ban in per-team ban order (1–7).

    Returns an empty DataFrame for non-Captains Mode matches.
    """
    if match.game_mode != CAPTAINS_MODE:
        return pd.DataFrame(columns=BAN_COLUMNS)

    bans = sorted(
        (event for event in match.draft if not event.is_pick and event.team in (2, 3)),
        key=lambda event: (event.team, event.slot_index),
    )
    rows = [
        {
            "match_id": match.match_id,
            "team": _team_label(event.team),
            "ban_num": (event.slot_index % 7) + 1,
            "hero": _short_hero(event.hero_name, event.hero_id),
        }
        for event in bans
    ]
    return pd.DataFrame(rows, columns=BAN_COLUMNS)


def summarize_draft(picks: pd.DataFrame, bans: pd.DataFrame) -> str:
    """Return a concise phase and closing-pick summary across parsed Captains Mode matches."""
    if picks.empty:
        return "No Captains Mode draft picks found."

    lines: list[str] = []
    n_matches = int(picks["match_id"].nunique())
    n_bans = len(bans)
    lines.append(
        f"{n_matches} Captains Mode match{'es' if n_matches != 1 else ''} ({len(picks)} picks, {n_bans} bans):"
    )

    for phase, label in (
        ("open", "Opening (pick 1)"),
        ("mid", "Mid (picks 2–4)"),
        ("close", "Closing (pick 5)"),
    ):
        sub = picks[picks["phase"] == phase]
        if sub.empty:
            continue
        cores = int(sub["core"].sum())
        core_pct = 100.0 * cores / len(sub)
        med_nw = round(float(sub["nw_10m"].median()))
        med_eff = round(float(sub["lane_eff"].median()), 1)
        med_dmg = round(float(sub["hero_dmg"].median()))
        lines.append(
            f"  {label:16s}: {len(sub):2d} picks, {cores:2d} cores ({core_pct:5.1f}%), "
            f"median 10m NW {med_nw:,}, lane eff {med_eff:.1f}%, hero dmg {med_dmg:,}"
        )

    close = picks[picks["phase"] == "close"]
    decided = 0
    richer_won = 0
    for _, grp in close.groupby("match_id"):
        if len(grp) != 2:
            continue
        ordered = grp.sort_values("nw_10m", ascending=False)
        if pd.isna(ordered.iloc[0]["won"]) or int(ordered.iloc[0]["nw_10m"]) == int(
            ordered.iloc[1]["nw_10m"]
        ):
            continue
        decided += 1
        if bool(ordered.iloc[0]["won"]):
            richer_won += 1
    if decided:
        lines.append(
            f"Closing-pick lead: the team with the richer 5th pick at 10:00 won {richer_won} of {decided} matches."
        )

    if not bans.empty:
        if n_matches == 1:
            for team in ("radiant", "dire"):
                team_bans = bans[bans["team"] == team].sort_values("ban_num")["hero"].tolist()
                if team_bans:
                    lines.append(f"{team.title()} bans ({len(team_bans)}): {', '.join(team_bans)}.")
        else:
            top = bans["hero"].value_counts().head(5)
            top_str = ", ".join(f"{hero} ({count})" for hero, count in top.items())
            lines.append(f"Most banned: {top_str}.")

    return "\n".join(lines)


def main(argv: list[str]) -> None:
    if not argv:
        sys.exit("usage: python examples/cookbook/draft.py <replay.dem> [...]")

    if len(argv) == 1:
        matches = [gem.parse(argv[0])]
    else:
        matches = [result.match for result in gem.parse_many(argv) if result.match is not None]
    skipped = sum(1 for match in matches if match.game_mode != CAPTAINS_MODE)
    pick_frames = [frame for frame in (draft_table(match) for match in matches) if not frame.empty]
    ban_frames = [frame for frame in (ban_table(match) for match in matches) if not frame.empty]
    picks = (
        pd.concat(pick_frames, ignore_index=True)
        if pick_frames
        else pd.DataFrame(columns=PICK_COLUMNS)
    )
    bans = (
        pd.concat(ban_frames, ignore_index=True)
        if ban_frames
        else pd.DataFrame(columns=BAN_COLUMNS)
    )

    if skipped:
        print(f"Skipped {skipped} non-Captains Mode replay{'s' if skipped != 1 else ''}.\n")
    if not picks.empty:
        print(picks.to_string(index=False))
        print()
    print(summarize_draft(picks, bans))


if __name__ == "__main__":
    main(sys.argv[1:])
