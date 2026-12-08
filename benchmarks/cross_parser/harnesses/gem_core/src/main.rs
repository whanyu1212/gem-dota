use std::collections::HashMap;
use std::env;
use std::path::Path;
use std::process;
use std::time::Instant;

use gem_core::collectors::EntityCollectors;
use gem_core::replay::{ReplayObserver, parse_replay_file};
use gem_core::schema::{FieldPath, FieldValue, SendTableSchema, SerializerId};
use gem_core::state::combat_log::CombatLogEntry;
use gem_core::state::entities::{Entity, EntityOp, resolve_field};

const SAMPLE_INTERVAL_TICKS: u32 = 30;
const HERO_PREFIX: &str = "CDOTA_Unit_Hero_";

struct CoordPaths {
    cell_x: Option<FieldPath>,
    cell_y: Option<FieldPath>,
    vec_x: Option<FieldPath>,
    vec_y: Option<FieldPath>,
}

#[derive(Default)]
struct MinimalObserver {
    combat_log_entries: u64,
    hero_samples: u64,
    coord_checksum: f64,
    last_sample_tick: HashMap<u32, u32>,
    path_cache: HashMap<SerializerId, CoordPaths>,
}

fn as_u32(val: &FieldValue) -> Option<u32> {
    match val {
        FieldValue::Unsigned(v) => Some(*v as u32),
        FieldValue::Signed(v) => Some(*v as u32),
        _ => None,
    }
}

fn as_f64(val: &FieldValue) -> Option<f64> {
    match val {
        FieldValue::Float(v) if v.is_finite() => Some(*v),
        FieldValue::Unsigned(v) => Some(*v as f64),
        FieldValue::Signed(v) => Some(*v as f64),
        _ => None,
    }
}

impl ReplayObserver for MinimalObserver {
    fn on_schema(&mut self, _schema: &SendTableSchema) {
        self.path_cache.clear();
    }

    fn on_combat_log(&mut self, _entry: &CombatLogEntry) {
        self.combat_log_entries += 1;
    }

    fn on_entity(&mut self, tick: u32, schema: &SendTableSchema, entity: &Entity, op: EntityOp) {
        if !entity.class_name.starts_with(HERO_PREFIX) {
            return;
        }
        if op.has(EntityOp::DELETED) {
            self.last_sample_tick.remove(&entity.index);
            return;
        }
        if let Some(&last) = self.last_sample_tick.get(&entity.index)
            && tick < last.saturating_add(SAMPLE_INTERVAL_TICKS)
        {
            return;
        }
        let Some(serializer) = entity.serializer else {
            return;
        };
        let paths = self
            .path_cache
            .entry(serializer)
            .or_insert_with(|| CoordPaths {
                cell_x: resolve_field(schema, serializer, "CBodyComponent.m_cellX"),
                cell_y: resolve_field(schema, serializer, "CBodyComponent.m_cellY"),
                vec_x: resolve_field(schema, serializer, "CBodyComponent.m_vecX"),
                vec_y: resolve_field(schema, serializer, "CBodyComponent.m_vecY"),
            });
        let (Some(cx_p), Some(cy_p), Some(vx_p), Some(vy_p)) = (
            paths.cell_x.as_ref(),
            paths.cell_y.as_ref(),
            paths.vec_x.as_ref(),
            paths.vec_y.as_ref(),
        ) else {
            return;
        };
        let (Some(cx), Some(cy), Some(vx), Some(vy)) = (
            entity.state.get(cx_p).and_then(as_u32),
            entity.state.get(cy_p).and_then(as_u32),
            entity.state.get(vx_p).and_then(as_f64),
            entity.state.get(vy_p).and_then(as_f64),
        ) else {
            return;
        };
        let x = f64::from(cx) * 128.0 + vx;
        let y = f64::from(cy) * 128.0 + vy;
        self.coord_checksum += x + y;
        self.hero_samples += 1;
        self.last_sample_tick.insert(entity.index, tick);
    }
}

fn run_one(mode: &str, path: &Path) -> Result<(), String> {
    let start = Instant::now();
    match mode {
        "minimal" => {
            let mut obs = MinimalObserver::default();
            let replay = parse_replay_file(path, &mut obs).map_err(|e| e.to_string())?;
            if let Some(err) = replay.parse_error {
                return Err(format!("parse_error at tick {}: {err}", replay.tick));
            }
            let wall_s = start.elapsed().as_secs_f64();
            println!(
                "{{\"engine\":\"gem-core-minimal\",\"file\":{:?},\"wall_s\":{wall_s:.6},\"end_tick\":{},\"combat_log_entries\":{},\"hero_samples\":{},\"coord_checksum\":{:.2}}}",
                path.display(),
                replay.tick,
                obs.combat_log_entries,
                obs.hero_samples,
                obs.coord_checksum,
            );
        }
        "full" => {
            let mut collectors = EntityCollectors::new(std::iter::empty::<(i32, String)>(), 30);
            let replay = parse_replay_file(path, &mut collectors).map_err(|e| e.to_string())?;
            if let Some(err) = replay.parse_error {
                return Err(format!("parse_error at tick {}: {err}", replay.tick));
            }
            let records = collectors.finish_for_match(&replay);
            let wall_s = start.elapsed().as_secs_f64();
            println!(
                "{{\"engine\":\"gem-core-full\",\"file\":{:?},\"wall_s\":{wall_s:.6},\"end_tick\":{},\"combat_log_entries\":{},\"snapshots\":{},\"wards\":{}}}",
                path.display(),
                replay.tick,
                replay.messages.combat_log.len(),
                records.players.snapshots.len(),
                records.ward_events.len(),
            );
        }
        other => return Err(format!("unknown mode: {other}")),
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut mode = "minimal".to_string();
    let mut files: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--mode" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("--mode requires an argument (minimal|full)");
                    process::exit(2);
                }
                mode = args[i].clone();
            }
            path => files.push(path.to_string()),
        }
        i += 1;
    }
    if files.is_empty() {
        eprintln!("Usage: gem-core-bench [--mode minimal|full] <replay.dem>...");
        process::exit(2);
    }
    for file in &files {
        if let Err(err) = run_one(&mode, Path::new(file)) {
            eprintln!("error parsing {file}: {err}");
            process::exit(1);
        }
    }
}
