//! Objective records in callback order, matching gem's objective extractor.
#[derive(Debug, Default, PartialEq)]
pub struct ObjectiveRecords {
    pub tower_kills: Vec<TowerKill>,
    pub barracks_kills: Vec<BarracksKill>,
    pub roshan_kills: Vec<RoshanKill>,
    pub tormentor_kills: Vec<TormentorKill>,
    pub aegis_events: Vec<AegisEvent>,
    pub shrine_kills: Vec<ShrineKill>,
    pub courier_deaths: Vec<CourierDeath>,
    pub banner_plants: Vec<BannerPlant>,
}

/// Tower destruction, including its owning team and the raw damage source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TowerKill {
    pub tick: u32,
    pub team: u32,
    pub killer: String,
    pub tower_name: String,
    pub killer_source: String,
    pub killer_team: Option<u32>,
}

/// Barracks destruction, including its owning team and the raw damage source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarracksKill {
    pub tick: u32,
    pub team: u32,
    pub killer: String,
    pub barracks_name: String,
    pub killer_source: String,
    pub killer_team: Option<u32>,
}

/// A Roshan death and the observed item entities belonging to that spawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoshanKill {
    pub tick: u32,
    pub killer: String,
    pub kill_number: usize,
    pub drops: Vec<&'static str>,
    pub killer_source: String,
    pub killer_team: Option<u32>,
}

/// A Tormentor death and its last live inventory. Missing chat attribution is -1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TormentorKill {
    pub tick: u32,
    pub killer: String,
    pub killer_player_id: i32,
    pub kill_number: usize,
    pub killer_team: Option<u32>,
    pub drops: Vec<&'static str>,
}

/// Shrine destruction and the team that owned it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShrineKill {
    pub tick: u32,
    pub team: u32,
}

/// Aegis pickup, steal, or denial as reported in chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AegisEvent {
    pub tick: u32,
    pub player_id: i32,
    pub event_type: &'static str,
}

/// A banner unit's transition into the alive state.
#[derive(Debug, Clone, PartialEq)]
pub struct BannerPlant {
    pub tick: u32,
    pub team: i64,
    pub player_id: i64,
    pub x: Option<f64>,
    pub y: Option<f64>,
}

/// Courier death with the raw attacker and damage source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CourierDeath {
    pub tick: u32,
    pub killer: String,
    pub killer_source: String,
}
