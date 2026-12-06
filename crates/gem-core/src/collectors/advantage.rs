//! OpenDota team advantage from complete minute batches of earned totals.

use std::collections::{BTreeMap, BTreeSet};

use super::gold_ledger::IntervalSnapshot;

const TEAM_SLOTS: usize = 5;

/// Radiant's cumulative earned gold and XP minus Dire's at one game minute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdvantageSample {
    pub time_s: i64,
    pub gold: i128,
    pub xp: i128,
}

pub(super) fn from_intervals(snapshots: &[IntervalSnapshot]) -> Vec<AdvantageSample> {
    let mut expected = BTreeSet::new();
    let mut by_time = BTreeMap::<i64, BTreeMap<usize, &IntervalSnapshot>>::new();
    for row in snapshots.iter().filter(|row| matches!(row.team, 2 | 3)) {
        if row.player_id < 10 {
            expected.insert(row.player_id);
        }
        if row.time_s >= 0 {
            by_time
                .entry(row.time_s)
                .or_default()
                .insert(row.player_id, row);
        }
    }

    by_time
        .into_iter()
        .filter(|(_, players)| {
            players.keys().eq(expected.iter())
                && players.values().all(|row| row.team_slot < TEAM_SLOTS)
        })
        .map(|(time_s, players)| {
            let mut sample = AdvantageSample {
                time_s,
                gold: 0,
                xp: 0,
            };
            for row in players.values() {
                let sign = if row.team == 2 { 1 } else { -1 };
                sample.gold += sign * i128::from(row.gold);
                sample.xp += sign * i128::from(row.xp);
            }
            sample
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(time_s: i64, player_id: usize, team: u8, gold: i64) -> IntervalSnapshot {
        IntervalSnapshot {
            tick: 0,
            time_s,
            player_id,
            player_slot: 0,
            team,
            team_slot: 0,
            hero_name: String::new(),
            gold,
            xp: gold * 2,
            lh: 0,
            dn: 0,
            net_worth: 0,
            camps_stacked: None,
            tower_damage: None,
            hero_damage: None,
            ledger: None,
        }
    }

    #[test]
    fn uses_complete_interval_batches() {
        let snapshots = [
            row(60, 0, 2, 30),
            row(0, 0, 2, 15),
            row(0, 5, 3, 11),
            row(-1, 5, 3, 10),
            row(0, 0, 2, 13),
            row(120, 5, 3, 41),
            row(120, 0, 2, 38),
            row(120, 10, 0, 500),
            row(180, 0, 2, 50),
            row(180, 5, 3, 60),
            IntervalSnapshot {
                team_slot: 5,
                ..row(180, 5, 3, 0)
            },
        ];
        assert_eq!(
            from_intervals(&snapshots),
            [
                AdvantageSample {
                    time_s: 0,
                    gold: 2,
                    xp: 4
                },
                AdvantageSample {
                    time_s: 120,
                    gold: -3,
                    xp: -6
                },
            ]
        );
        assert!(from_intervals(&[]).is_empty());
    }
}
