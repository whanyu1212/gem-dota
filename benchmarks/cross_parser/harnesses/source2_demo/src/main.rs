use std::collections::HashMap;
use std::env;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::process;
use std::time::Instant;

use source2_demo::prelude::*;

const SAMPLE_INTERVAL_TICKS: u32 = 30;
const HERO_PREFIX: &str = "CDOTA_Unit_Hero_";

#[derive(Default)]
struct BenchObserver {
    end_tick: u32,
    combat_log_entries: u64,
    hero_samples: u64,
    coord_checksum: f64,
    last_sample_tick: HashMap<u32, u32>,
}

#[observer]
#[uses_entities]
#[uses_combat_log]
impl BenchObserver {
    #[on_combat_log]
    fn handle_combat_log(&mut self, _cle: &CombatLogEntry) -> ObserverResult {
        self.combat_log_entries += 1;
        Ok(())
    }

    #[on_entity]
    fn handle_entity(
        &mut self,
        ctx: &Context,
        event: EntityEvents,
        entity: &Entity,
    ) -> ObserverResult {
        let tick = ctx.tick();
        if tick > self.end_tick {
            self.end_tick = tick;
        }
        if !entity.class().name().starts_with(HERO_PREFIX) {
            return Ok(());
        }
        let idx = entity.index();
        if event == EntityEvents::Deleted {
            self.last_sample_tick.remove(&idx);
            return Ok(());
        }
        if let Some(&last) = self.last_sample_tick.get(&idx)
            && tick < last.saturating_add(SAMPLE_INTERVAL_TICKS)
        {
            return Ok(());
        }
        let cx: Option<u32> = try_property!(entity, "CBodyComponent.m_cellX");
        let cy: Option<u32> = try_property!(entity, "CBodyComponent.m_cellY");
        let vx: Option<f32> = try_property!(entity, "CBodyComponent.m_vecX");
        let vy: Option<f32> = try_property!(entity, "CBodyComponent.m_vecY");
        if let (Some(cx), Some(cy), Some(vx), Some(vy)) = (cx, cy, vx, vy) {
            let x = f64::from(cx) * 128.0 + f64::from(vx);
            let y = f64::from(cy) * 128.0 + f64::from(vy);
            self.coord_checksum += x + y;
            self.hero_samples += 1;
            self.last_sample_tick.insert(idx, tick);
        }
        Ok(())
    }
}

fn run_one(path: &Path) -> anyhow::Result<()> {
    let start = Instant::now();
    let input = BufReader::with_capacity(64 * 1024, File::open(path)?);
    let mut parser = Parser::from_reader(input)?;
    let obs = parser.register_observer::<BenchObserver>();
    parser.run_to_end()?;
    let wall_s = start.elapsed().as_secs_f64();
    let o = obs.borrow();
    println!(
        "{{\"engine\":\"source2-demo\",\"file\":{:?},\"wall_s\":{wall_s:.6},\"end_tick\":{},\"combat_log_entries\":{},\"hero_samples\":{},\"coord_checksum\":{:.2}}}",
        path.display(),
        o.end_tick,
        o.combat_log_entries,
        o.hero_samples,
        o.coord_checksum,
    );
    Ok(())
}

fn main() {
    let files: Vec<String> = env::args().skip(1).collect();
    if files.is_empty() {
        eprintln!("Usage: source2-demo-bench <replay.dem>...");
        process::exit(2);
    }
    for file in &files {
        if let Err(err) = run_one(Path::new(file)) {
            eprintln!("error parsing {file}: {err}");
            process::exit(1);
        }
    }
}
