//! Coach-aware player resource counters from the same rows used for hero selection.

use crate::collectors::fields::read_integer;
use crate::collectors::visibility::CanonicalHeroes;
use crate::schema::{FieldPath, SendTableSchema};
use crate::state::entities::{Entity, resolve_field};

use super::{PlayerRecords, RESOURCE_CLASS};

const PLAYERS: usize = 10;
const RESOURCE_ROWS: usize = 30;
const COUNTERS: [&str; 3] = ["m_iKills", "m_iDeaths", "m_iAssists"];

/// One increase in a server-authoritative kill or death counter.
#[derive(Debug, PartialEq, Eq)]
pub struct CounterRise {
    pub tick: u32,
    pub player_id: usize,
    pub delta: i64,
}

/// Terminal scoreboard counts for one logical player.
#[derive(Debug, PartialEq, Eq)]
pub struct ScoreboardRow {
    pub player_id: usize,
    pub kills: i64,
    pub deaths: i64,
    pub assists: i64,
}

#[derive(Default)]
pub(super) struct Scoreboard {
    paths: [[Option<FieldPath>; 3]; RESOURCE_ROWS],
    last: [[Option<i64>; 3]; PLAYERS],
}

impl Scoreboard {
    pub(super) fn on_schema(&mut self, schema: &SendTableSchema) {
        let serializer = schema.serializer_id(RESOURCE_CLASS);
        self.paths = std::array::from_fn(|row| {
            COUNTERS.map(|field| {
                resolve_field(
                    schema,
                    serializer?,
                    &format!("m_vecPlayerTeamData.{row:04}.{field}"),
                )
            })
        });
    }

    pub(super) fn reset(&mut self) {
        self.last.fill([None; 3]);
    }

    pub(super) fn record_changes(
        &mut self,
        tick: u32,
        resource: &Entity,
        canonical: &CanonicalHeroes,
        records: &mut PlayerRecords,
    ) {
        for (player_id, previous) in self.last.iter_mut().enumerate() {
            let paths = &self.paths[canonical.resource_index(player_id)];
            let logs = [
                &mut records.kill_ticks,
                &mut records.death_ticks,
                &mut records.assist_ticks,
            ];
            for ((before, path), log) in previous.iter_mut().zip(paths).zip(logs) {
                let Some(current) = read_integer(resource, path) else {
                    continue;
                };
                if let Some(earlier) = before.replace(current).filter(|&earlier| current > earlier)
                {
                    log.push(CounterRise {
                        tick,
                        player_id,
                        delta: current - earlier,
                    });
                }
            }
        }
    }

    pub(super) fn final_rows(
        &self,
        resource: &Entity,
        canonical: &CanonicalHeroes,
    ) -> Vec<ScoreboardRow> {
        (0..PLAYERS)
            .filter_map(|player_id| {
                let paths = &self.paths[canonical.resource_index(player_id)];
                let [kills, deaths, assists] =
                    paths.each_ref().map(|path| read_integer(resource, path));
                (kills.is_some() || deaths.is_some() || assists.is_some()).then_some(
                    ScoreboardRow {
                        player_id,
                        kills: kills.unwrap_or_default(),
                        deaths: deaths.unwrap_or_default(),
                        assists: assists.unwrap_or_default(),
                    },
                )
            })
            .collect()
    }
}
