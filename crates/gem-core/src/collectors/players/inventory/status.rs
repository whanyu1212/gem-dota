//! Manta field_decoder.go and Clarity QAnglePitchYawOnlyDecoder.java decode
//! (pitch, yaw, 0). OpenDota Parse.java supplies the pause-aware engine clock.
//! The two GameTime_t deadlines are verified against 7.41 and 7.42 replays.

use super::super::identity::EntityRef;
use super::{Changes, DirtyHeroes, latest, record};
use crate::collectors::fields::read_integer;
use crate::replay::EntityReplayState;
use crate::schema::FieldValue;
use crate::state::entities::Entity;
use std::sync::Arc;

/// Last observed world yaw, in degrees from +X towards +Y.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeroFacing {
    pub yaw_degrees: f32,
    pub observed_tick: u32,
}

/// Raw engine timestamp and separately derived, pause-aware time left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeroTimer {
    pub deadline_s: f32,
    pub remaining_s: Option<f64>,
    pub observed_tick: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Source {
    pub(crate) hero: EntityRef,
    pub(crate) name: Arc<str>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StatusHistory {
    pub(crate) sources: Changes<Source>,
    // The yaw changes frequently. Keep only the float32 bits in its log.
    pub(crate) yaw: Changes<u32>,
    pub(crate) respawn: Changes<(u32, Option<bool>)>,
    pub(crate) rows: Changes<(EntityRef, usize)>,
    pub(crate) buyback: Changes<u32>,
}

fn deadline(value: &FieldValue) -> Option<u32> {
    let FieldValue::Float(v) = value else {
        return None;
    };
    let seconds = *v as f32;
    seconds.is_finite().then(|| seconds.to_bits())
}

fn yaw(value: &FieldValue) -> Option<u32> {
    let FieldValue::Vector3([_, y, _]) = value else {
        return None;
    };
    (0.0..360.0).contains(y).then(|| (*y as f32).to_bits())
}

impl StatusHistory {
    pub(in crate::collectors) fn current_hero<'a>(
        &self,
        manager: &'a crate::state::entities::EntityManager,
    ) -> Option<(&'a Entity, &Arc<str>)> {
        let source = self.sources.last()?.1.as_ref()?;
        Some((source.hero.resolve(manager)?, &source.name))
    }

    pub(super) fn bind(
        &mut self,
        state: EntityReplayState<'_>,
        dirty: &DirtyHeroes,
        hero: Option<(&Entity, Arc<str>)>,
        row: Option<(&Entity, usize)>,
    ) {
        record(
            &mut self.sources,
            state.tick,
            hero.map(|(h, name)| Source {
                hero: h.into(),
                name,
            }),
        );
        record(
            &mut self.rows,
            state.tick,
            row.map(|(data, slot)| (data.into(), slot)),
        );
        self.update(state, dirty);
    }

    pub(super) fn update(&mut self, state: EntityReplayState<'_>, dirty: &DirtyHeroes) {
        let hero = self
            .sources
            .last()
            .and_then(|(_, source)| source.as_ref()?.hero.resolve(state.manager));
        let (angle, respawn) = hero.and_then(|h| Some((h, dirty.hero_paths(h)?))).map_or(
            (None, None),
            |(h, [rotation, time, life])| {
                let read = |path: &Option<_>| h.state.get(path.as_ref()?);
                let angle = read(rotation).and_then(yaw);
                // On buyback the old deadline persists even though life state
                // returns to zero. Never rely on the slower sampled alive flag.
                let respawn = read(time).and_then(deadline).map(|bits| {
                    let alive = match read_integer(h, life) {
                        Some(0) => Some(true),
                        Some(1 | 2) => Some(false),
                        _ => None,
                    };
                    (bits, alive)
                });
                (angle, respawn)
            },
        );
        let buyback = self.rows.last().and_then(|(_, row)| {
            let (id, slot) = (*row)?;
            let team = id.resolve(state.manager)?;
            deadline(team.state.get(dirty.buyback_path(team, slot)?)?)
        });
        record(&mut self.yaw, state.tick, angle);
        record(&mut self.respawn, state.tick, respawn);
        record(&mut self.buyback, state.tick, buyback);
    }

    pub(crate) fn at_tick(
        &self,
        tick: u32,
        hero: &str,
        now: Option<f64>,
    ) -> (Option<HeroFacing>, Option<HeroTimer>, Option<HeroTimer>) {
        let (bound, source) = latest(&self.sources, tick);
        if !source.is_some_and(|s| s.name.as_ref() == hero) {
            return (None, None, None);
        }
        let (t, angle) = latest(&self.yaw, tick);
        let facing = angle.map(|bits| HeroFacing {
            yaw_degrees: f32::from_bits(bits),
            observed_tick: t.max(bound),
        });
        let (t, respawn) = latest(&self.respawn, tick);
        let respawn = respawn.map(|(bits, alive)| {
            let deadline_s = f32::from_bits(bits);
            let remaining_s = match alive {
                Some(true) => Some(0.0),
                Some(false) if deadline_s > 0.0 => remaining(deadline_s, now),
                _ => None,
            };
            HeroTimer {
                deadline_s,
                remaining_s,
                observed_tick: t.max(bound),
            }
        });
        let (t, buyback) = latest(&self.buyback, tick);
        let buyback = buyback.map(|bits| {
            let deadline_s = f32::from_bits(bits);
            let remaining_s = if deadline_s == 0.0 {
                Some(0.0)
            } else if deadline_s > 0.0 {
                remaining(deadline_s, now)
            } else {
                None
            };
            HeroTimer {
                deadline_s,
                remaining_s,
                observed_tick: t.max(bound).max(latest(&self.rows, tick).0),
            }
        });
        (facing, respawn, buyback)
    }
}

fn remaining(deadline: f32, now: Option<f64>) -> Option<f64> {
    now.map(|time| (f64::from(deadline) - time).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaw_is_the_second_angle_and_zero_is_observed() {
        for y in [0., 90., 358.59375] {
            assert_eq!(
                yaw(&FieldValue::Vector3([45., y, 0.])).map(f32::from_bits),
                Some(y as f32)
            );
        }
        for y in [-1., 360., f64::NAN] {
            assert_eq!(yaw(&FieldValue::Vector3([0., y, 0.])), None);
        }
        assert_eq!(yaw(&FieldValue::Float(90.)), None);
    }

    #[test]
    fn buyback_binding_gap_and_expiry_are_independent_of_yaw() {
        let entity = Entity {
            index: 1,
            serial: 2,
            class_id: 3,
            class_name: "hero".into(),
            serializer: None,
            active: true,
            state: Default::default(),
        };
        let mut history = StatusHistory::default();
        let source = Source {
            hero: (&entity).into(),
            name: "axe".into(),
        };
        record(&mut history.sources, 10, Some(source));
        record(&mut history.yaw, 10, Some(0f32.to_bits()));
        record(&mut history.buyback, 10, Some(0f32.to_bits()));
        record(&mut history.buyback, 20, Some(90f32.to_bits()));
        record(&mut history.buyback, 30, None);
        record(&mut history.buyback, 40, Some(90f32.to_bits()));
        let at = |t, now| history.at_tick(t, "axe", now).2;
        assert_eq!(at(9, None), None);
        assert_eq!(at(19, None).unwrap().remaining_s, Some(0.));
        assert_eq!(at(20, None).unwrap().remaining_s, None);
        assert_eq!(at(29, Some(89.)).unwrap().remaining_s, Some(1.));
        assert_eq!(at(30, Some(89.)), None);
        assert_eq!(
            at(40, Some(90.)).unwrap(),
            HeroTimer {
                deadline_s: 90.,
                remaining_s: Some(0.),
                observed_tick: 40
            }
        );
        assert_eq!(at(41, Some(91.)).unwrap().remaining_s, Some(0.));
        assert_eq!(
            history.at_tick(41, "axe", None).0,
            Some(HeroFacing {
                yaw_degrees: 0.,
                observed_tick: 10
            })
        );
    }
}
