//! Observed network fields only. In particular the owner is not necessarily
//! the hero whose model a copy replicates, or the player recorded at spawn.

use super::{CreepIdentity, CreepKind, UnitKind, UnitStatus, UpgradeTier, markers::Evidence};
use crate::collectors::{
    fields::{PositionPaths, read_integer, sig_mask, updated_hits_sig},
    visibility::{CanonicalHeroes, HERO_PREFIX, PLAYERS},
};
use crate::replay::EntityReplayState;
use crate::schema::{FieldPath, FieldValue, SendTableSchema, SerializerId};
use crate::state::entities::{Entity, resolve_field};

#[derive(Clone, Copy)]
enum Family {
    Hero,
    Summon,
    NamedSummon(&'static [&'static str]),
    Split,
    Creep,
}

impl Family {
    fn from_class(name: &str) -> Option<Self> {
        Some(match name {
            "CDOTA_Unit_Hero_Beastmaster_Boar"
            | "CDOTA_Unit_Hero_Beastmaster_Hawk"
            | "CDOTA_Unit_Hero_Beastmaster_Thunderhide"
            | "CDOTA_BaseNPC_Invoker_Forged_Spirit"
            | "CDOTA_BaseNPC_Warlock_Golem"
            | "CODTA_Unit_Warlock_Imp" => Self::Summon,
            // Both Horror forms share a class. Additive also includes vision helpers.
            "CDOTA_Unit_Bex_CosmicHorror" => Self::NamedSummon(&[
                "npc_dota_bex_cosmic_horror",
                "npc_dota_bex_cosmic_horror_lesser",
            ]),
            "CDOTA_BaseNPC_Additive" => Self::NamedSummon(&["npc_dota_bex_tendril"]),
            "CDOTA_Unit_Brewmaster_PrimalEarth"
            | "CDOTA_Unit_Brewmaster_PrimalStorm"
            | "CDOTA_Unit_Brewmaster_PrimalFire" => Self::Split,
            "CDOTA_BaseNPC_Creep"
            | "CDOTA_BaseNPC_Creep_Neutral"
            | "CDOTA_BaseNPC_Creep_Lane"
            | "CDOTA_BaseNPC_Creep_Siege" => Self::Creep,
            _ if name.starts_with(HERO_PREFIX) => Self::Hero,
            _ => return None,
        })
    }

    fn kind(
        self,
        fields: &Paths,
        e: &Entity,
        name: Option<&str>,
        m: &Evidence,
    ) -> Option<UnitKind> {
        let summoned = read_integer(e, &fields.summoned) == Some(1);
        match self {
            Self::Hero
                if m.tempest_double && e.class_name.as_ref() == "CDOTA_Unit_Hero_ArcWarden" =>
            {
                // Contradictory copy markers cannot establish a unit kind.
                (!m.illusion && !m.projection && read_integer(e, &fields.clone) != Some(1))
                    .then_some(UnitKind::TempestDouble)
            }
            Self::Hero if read_integer(e, &fields.clone) == Some(1) => Some(UnitKind::Clone),
            Self::Hero if m.illusion => Some(UnitKind::Illusion),
            Self::Hero if m.projection => Some(UnitKind::Projection),
            Self::Split => Some(UnitKind::Split),
            Self::Summon if summoned => Some(UnitKind::Summon),
            Self::NamedSummon(names) if summoned && name.is_some_and(|n| names.contains(&n)) => {
                Some(UnitKind::Summon)
            }
            Self::Creep if summoned && name.is_some_and(is_summon) => Some(UnitKind::Summon),
            Self::Creep
                if name == Some("npc_dota_neutral_mud_golem_split")
                    && handle(e, &fields.owner).is_some() =>
            {
                Some(UnitKind::Split)
            }
            Self::Creep if m.dominated || m.infested => Some(UnitKind::Converted),
            _ => None,
        }
    }
}

fn is_summon(name: &str) -> bool {
    matches!(
        name,
        "npc_dota_dire_eidolon"
            | "npc_dota_greater_eidolon"
            | "npc_dota_eidolon"
            | "npc_dota_lesser_eidolon"
            | "npc_dota_lycan_wolf1"
            | "npc_dota_lycan_wolf2"
            | "npc_dota_lycan_wolf3"
            | "npc_dota_lycan_wolf4"
            | "npc_dota_necronomicon_warrior_3"
            | "npc_dota_necronomicon_archer_3"
            | "npc_dota_dark_troll_warlord_skeleton_warrior"
    )
}

fn handle(e: &Entity, path: &Option<FieldPath>) -> Option<u32> {
    u32::try_from(read_integer(e, path)?)
        .ok()
        .filter(|&h| h != 0xff_ffff)
}

fn player(e: &Entity, path: &Option<FieldPath>) -> Option<usize> {
    usize::try_from(read_integer(e, path)?)
        .ok()
        .filter(|&p| p < PLAYERS)
}

pub(super) struct Paths {
    family: Family,
    creep: Option<Box<CreepPaths>>,
    team: Option<FieldPath>,
    hp: Option<FieldPath>,
    max_hp: Option<FieldPath>,
    name: Option<FieldPath>,
    life: Option<FieldPath>,
    waiting: Option<FieldPath>,
    owner: Option<FieldPath>,
    npc: Option<FieldPath>,
    player_owner: Option<FieldPath>,
    player: Option<FieldPath>,
    control: Option<FieldPath>,
    replicated: Option<FieldPath>,
    summoned: Option<FieldPath>,
    clone: Option<FieldPath>,
    illusion: Option<FieldPath>,
    pub position: PositionPaths,
    identity_mask: u64,
    mask: u64,
}

impl Paths {
    pub(super) fn named_summon(s: &SendTableSchema, id: SerializerId) -> Option<Self> {
        let Family::NamedSummon(_) = Family::from_class(&s.serializers()[id.index()].name)? else {
            return None;
        };
        Self::new(s, id, false)
    }

    pub(super) fn summon_team(&self, state: EntityReplayState<'_>, e: &Entity) -> Option<u8> {
        let team @ (2 | 3) = read_integer(e, &self.team)? else {
            return None;
        };
        if !self.alive(e) || read_integer(e, &self.waiting) != Some(0) {
            return None;
        }
        let name = self.unit_name(state, e)?;
        let kind = self
            .family
            .kind(self, e, Some(&name), &Evidence::default())?;
        (kind == UnitKind::Summon).then_some(team as u8)
    }

    pub fn new(s: &SendTableSchema, id: SerializerId, creeps: bool) -> Option<Self> {
        let family = Family::from_class(&s.serializers()[id.index()].name)?;
        let f = |n: &str| resolve_field(s, id, n);
        let mut p = Self {
            family,
            creep: if creeps
                && matches!(
                    s.serializers()[id.index()].name.as_ref(),
                    "CDOTA_BaseNPC_Creep_Lane" | "CDOTA_BaseNPC_Creep_Siege"
                ) {
                Some(Box::new(CreepPaths {
                    attacks: f("m_iAttackCapabilities"),
                    parent: f("CBodyComponent.m_hParent"),
                    abilities: std::array::from_fn(|i| f(&format!("m_vecAbilities.{i:04}"))),
                }))
            } else {
                None
            },
            team: f("m_iTeamNum"),
            hp: f("m_iHealth"),
            max_hp: f("m_iMaxHealth"),
            name: f("m_iUnitNameStringTableIndex"),
            life: f("m_lifeState"),
            waiting: f("m_bIsWaitingToSpawn"),
            owner: f("m_hOwnerEntity"),
            npc: f("m_hOwnerNPC"),
            player_owner: f("m_nPlayerOwnerID"),
            player: f("m_iPlayerID"),
            control: f("m_iIsControllableByPlayer64"),
            replicated: f("m_hReplicatingOtherHeroModel"),
            summoned: f("m_bIsSummoned"),
            clone: f("m_bIsClone"),
            illusion: f("m_bIsIllusion"),
            position: PositionPaths::resolve(s, id),
            identity_mask: 0,
            mask: 0,
        };
        p.identity_mask = sig_mask(
            [
                &p.team,
                &p.name,
                &p.life,
                &p.waiting,
                &p.owner,
                &p.replicated,
                &p.summoned,
                &p.clone,
            ]
            .into_iter()
            .flatten(),
        );
        if let Some(c) = &p.creep {
            p.identity_mask |= sig_mask(
                [&c.attacks, &c.parent, &p.control]
                    .into_iter()
                    .chain(&c.abilities)
                    .flatten(),
            );
        }
        p.mask = p.identity_mask
            | sig_mask(
                [
                    &p.illusion,
                    &p.hp,
                    &p.max_hp,
                    &p.npc,
                    &p.player_owner,
                    &p.player,
                    &p.control,
                ]
                .into_iter()
                .chain(p.position.paths())
                .flatten(),
            );
        Some(p)
    }

    pub fn changed(&self, e: &Entity, tracked: bool) -> bool {
        e.state.updated_paths().is_none_or(|p| {
            updated_hits_sig(
                p,
                if tracked {
                    self.mask
                } else {
                    self.identity_mask
                },
            )
        })
    }

    pub fn alive(&self, e: &Entity) -> bool {
        read_integer(e, &self.life) == Some(0) && read_integer(e, &self.waiting) != Some(1)
    }

    pub fn is_creep(&self) -> bool {
        self.creep.is_some()
    }

    fn unit_name(&self, state: EntityReplayState<'_>, e: &Entity) -> Option<std::sync::Arc<str>> {
        read_integer(e, &self.name)
            .and_then(|n| state.string_tables.by_name("UnitNames")?.get(n))
            .map(|entry| entry.key.clone())
            .filter(|n| !n.is_empty())
    }

    fn control_mask(&self, e: &Entity) -> Option<u64> {
        self.control.as_ref().and_then(|p| match e.state.get(p)? {
            FieldValue::Unsigned(v) => Some(*v),
            FieldValue::Signed(v) => u64::try_from(*v).ok(),
            _ => None,
        })
    }

    pub fn health(&self, e: &Entity) -> (Option<i32>, Option<i32>) {
        let value = |p| i32::try_from(read_integer(e, p)?).ok();
        (value(&self.hp), value(&self.max_hp))
    }

    pub fn world_xy(&self, e: &Entity) -> Option<(f32, f32)> {
        // Scene node coordinates can be relative to an attachment during Pulverize.
        if handle(e, &self.creep.as_ref()?.parent).is_some() {
            return None;
        }
        let (x, y) = self.position.read(e)?;
        let xy = (x as f32, y as f32);
        (xy.0.is_finite() && xy.1.is_finite()).then_some(xy)
    }

    pub fn creep_identity(
        &self,
        state: EntityReplayState<'_>,
        heroes: &CanonicalHeroes,
        e: &Entity,
        m: &Evidence,
    ) -> Option<CreepIdentity> {
        // The converted-unit layer also supports schemas without a waiting
        // flag. Require positive evidence of activation only in this view.
        if read_integer(e, &self.waiting) != Some(0) {
            return None;
        }
        let c = self.creep.as_ref()?;
        let team @ (2 | 3) = read_integer(e, &self.team)? else {
            return None;
        };
        let unit_name = self.unit_name(state, e);
        let (kind, upgrade_tier) = c.classify(state, e, unit_name.as_deref());
        let owner_handle = handle(e, &self.owner);
        Some(CreepIdentity {
            kind,
            upgrade_tier,
            unit_name,
            team,
            owner_handle,
            owner_player_id: owner_handle.and_then(|h| heroes.unit_owner(state.manager, h)),
            control_mask: self.control_mask(e),
            dominated: m.dominated,
            infested: m.infested,
            parent_handle: handle(e, &c.parent),
        })
    }

    pub fn read(
        &self,
        state: EntityReplayState<'_>,
        heroes: &CanonicalHeroes,
        e: &Entity,
        start: u32,
        m: Evidence,
    ) -> Option<UnitStatus> {
        let team @ (2 | 3) = read_integer(e, &self.team)? else {
            return None;
        };
        let unit_name = self.unit_name(state, e);
        let kind = self.family.kind(self, e, unit_name.as_deref(), &m)?;
        if matches!(self.family, Family::Hero) && heroes.is_assigned(state.manager, e.handle()) {
            return None;
        }
        let owner_handle = handle(e, &self.owner);
        let owner_player_id = owner_handle.and_then(|h| heroes.unit_owner(state.manager, h));
        let control_mask = self.control_mask(e);
        let flag = |path| read_integer(e, path).map(|v| v == 1);
        Some(UnitStatus {
            summoned_flag: flag(&self.summoned),
            clone_flag: flag(&self.clone),
            illusion_flag: flag(&self.illusion),
            kind,
            unit_name,
            team,
            life_start_tick: start,
            hp: read_integer(e, &self.hp),
            max_hp: read_integer(e, &self.max_hp),
            owner_handle,
            owner_player_id,
            owner_npc_handle: handle(e, &self.npc),
            player_owner_id: player(e, &self.player_owner),
            player_id: player(e, &self.player),
            control_mask,
            replicated_hero_handle: handle(e, &self.replicated),
            illusion_label: m.label,
            illusion_caster_handle: m.caster,
            dominated: m.dominated,
            infested: m.infested,
        })
    }
}

struct CreepPaths {
    attacks: Option<FieldPath>,
    parent: Option<FieldPath>,
    abilities: [Option<FieldPath>; 3],
}

const FLAG: &str = "CDOTA_Ability_FlagBearer_Creep_Aura_Effect";
const MELEE: &str = "CDOTA_Ability_Creep_Irresolute";

pub(super) fn creep_ability(name: &str) -> bool {
    matches!(name, FLAG | MELEE)
}

impl CreepPaths {
    fn classify(
        &self,
        state: EntityReplayState<'_>,
        e: &Entity,
        name: Option<&str>,
    ) -> (Option<CreepKind>, Option<UpgradeTier>) {
        let siege = e.class_name.as_ref() == "CDOTA_BaseNPC_Creep_Siege";
        let named = name
            .and_then(named_variant)
            .filter(|(kind, _)| (*kind == CreepKind::Siege) == siege);
        if let Some((kind, tier)) = named {
            return (Some(kind), Some(tier));
        }
        let kind = if siege {
            Some(CreepKind::Siege)
        } else {
            match read_integer(e, &self.attacks) {
                Some(2) => Some(CreepKind::Ranged),
                Some(1) => self.melee_kind(state, e),
                _ => None,
            }
        };
        (kind, None)
    }

    // Older builds lack UnitNames. The flag belongs to the ability holder,
    // not every recipient of the aura. Resolve the complete handle at packet end.
    fn melee_kind(&self, state: EntityReplayState<'_>, e: &Entity) -> Option<CreepKind> {
        // On 7.41 the last handle in both layouts has no network entity.
        // Ordinary melee has [Irresolute, trailing], whereas a flagbearer
        // has [Irresolute, FlagBearer, trailing]. An unresolved middle
        // handle in a three-slot layout must never imply ordinary melee.
        let handles = self.abilities.each_ref().map(|path| handle(e, path));
        let classes = handles.map(|h| {
            state
                .manager
                .find_by_handle(h?)
                .filter(|a| a.active)
                .map(|a| a.class_name.as_ref())
        });
        if classes.contains(&Some(FLAG)) {
            Some(CreepKind::Flagbearer)
        } else if classes[0] == Some(MELEE) && handles[1].is_some() && handles[2].is_none() {
            Some(CreepKind::Melee)
        } else {
            None
        }
    }
}

fn named_variant(name: &str) -> Option<(CreepKind, UpgradeTier)> {
    let (stem, tier) = if let Some(s) = name.strip_suffix("_upgraded_mega") {
        (s, UpgradeTier::Mega)
    } else if let Some(s) = name.strip_suffix("_upgraded") {
        (s, UpgradeTier::Upgraded)
    } else {
        (name, UpgradeTier::Base)
    };
    let kind = match stem {
        "npc_dota_creep_goodguys_melee" | "npc_dota_creep_badguys_melee" => CreepKind::Melee,
        "npc_dota_creep_goodguys_flagbearer" | "npc_dota_creep_badguys_flagbearer" => {
            CreepKind::Flagbearer
        }
        "npc_dota_creep_goodguys_ranged" | "npc_dota_creep_badguys_ranged" => CreepKind::Ranged,
        "npc_dota_goodguys_siege" | "npc_dota_badguys_siege" => CreepKind::Siege,
        _ => return None,
    };
    Some((kind, tier))
}
