//! Observed network fields only. In particular the owner is not necessarily
//! the hero whose model a copy replicates, or the player recorded at spawn.

use super::{UnitKind, UnitStatus, markers::Evidence};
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
            Self::Hero if read_integer(e, &fields.clone) == Some(1) => Some(UnitKind::Clone),
            Self::Hero if m.illusion => Some(UnitKind::Illusion),
            Self::Hero if m.projection => Some(UnitKind::Projection),
            Self::Split => Some(UnitKind::Split),
            Self::Summon if summoned => Some(UnitKind::Summon),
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
    pub fn new(s: &SendTableSchema, id: SerializerId) -> Option<Self> {
        let family = Family::from_class(&s.serializers()[id.index()].name)?;
        let f = |n| resolve_field(s, id, n);
        let mut p = Self {
            family,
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
        let unit_name = read_integer(e, &self.name)
            .and_then(|n| state.string_tables.by_name("UnitNames")?.get(n))
            .map(|entry| entry.key.clone())
            .filter(|n| !n.is_empty());
        let kind = self.family.kind(self, e, unit_name.as_deref(), &m)?;
        if matches!(self.family, Family::Hero) && heroes.is_assigned(state.manager, e.handle()) {
            return None;
        }
        let owner_handle = handle(e, &self.owner);
        let owner_player_id = owner_handle.and_then(|h| heroes.unit_owner(state.manager, h));
        let control_mask = self.control.as_ref().and_then(|p| match e.state.get(p)? {
            FieldValue::Unsigned(v) => Some(*v),
            FieldValue::Signed(v) => u64::try_from(*v).ok(),
            _ => None,
        });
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
